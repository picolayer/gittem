//! The project's toolchain: which tool type-checks, lints, formats, tests and measures coverage,
//! per language. One place that diagnostics, `gm test`, coverage and `gm up` all read.
//!
//! Resolution, per language and job:
//!   1. `[tools]` in `gittem.toml` (a known tool name, or `off`);
//!   2. what the repository already uses (dependencies and config files);
//!   3. gittem's defaults: fast tools that work with no configuration (ruff, ty, tsc, biome,
//!      clippy, dotnet build), offered by `gm up` to repositories that have none.
//!
//! Each tool runs in a *unit*: the folder holding its project file (pyproject.toml, tsconfig.json,
//! Cargo.toml, a .csproj), so a monorepo gets one run per package.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// How a tool reports problems, for the diagnostics parser.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Output {
    /// `path:line:col: [severity] CODE message` (ruff, ty, mypy concise).
    Concise,
    /// `path(line,col): error TS1234: message` (tsc, msbuild/dotnet).
    Paren,
    /// cargo `--message-format=json`.
    CargoJson,
    /// ESLint `-f json`.
    EslintJson,
    /// Biome `--reporter=github`: `::error file=…,line=…,col=…::message`.
    Github,
    /// Pass/fail only (tests, formatters).
    ExitCode,
}

#[derive(Debug, Clone, Serialize)]
pub struct ToolDef {
    pub name: &'static str,
    pub lang: &'static str,
    /// typecheck | lint | format | test | coverage
    pub job: &'static str,
    /// The project file that marks a unit the tool runs in.
    pub unit: &'static str,
    /// Executable, found in the unit's .venv/bin or node_modules/.bin (walking up), then PATH.
    pub bin: &'static str,
    /// Arguments; `{files}` is replaced by the files to check (scoped tools), else dropped.
    pub args: &'static [&'static str],
    /// Can check only given files (fast per save); else it checks the whole unit.
    pub scoped: bool,
    pub output: Output,
    /// `--watch` arguments for a warm, incremental process, when the tool has one.
    pub watch: &'static [&'static str],
    /// How to add it to the project.
    pub install: &'static str,
    /// Dependency or config names that show the project already uses it.
    pub signals: &'static [&'static str],
    /// Environment the tool needs (e.g. Node heap for big TypeScript projects).
    pub env: &'static [(&'static str, &'static str)],
}

const TSC_ENV: &[(&str, &str)] = &[("NODE_OPTIONS", "--max-old-space-size=8192")];

pub const TOOLS: &[ToolDef] = &[
    // Python
    ToolDef {
        name: "ruff",
        lang: "python",
        job: "lint",
        unit: "pyproject.toml",
        bin: "ruff",
        args: &["check", "--output-format", "concise", "--no-fix", "--force-exclude", "--quiet", "{files}"],
        scoped: true,
        output: Output::Concise,
        watch: &[],
        install: "uv add --dev ruff",
        signals: &["ruff", "[tool.ruff]", "ruff.toml"],
        env: &[],
    },
    ToolDef {
        name: "ty",
        lang: "python",
        job: "typecheck",
        unit: "pyproject.toml",
        bin: "ty",
        args: &["check", "--output-format", "concise", "--no-progress"],
        scoped: false,
        output: Output::Concise,
        watch: &["check", "--watch", "--output-format", "concise", "--no-progress"],
        install: "uv add --dev ty",
        signals: &["ty", "[tool.ty]", "ty.toml"],
        env: &[],
    },
    ToolDef {
        name: "pyright",
        lang: "python",
        job: "typecheck",
        unit: "pyproject.toml",
        bin: "pyright",
        args: &[],
        scoped: false,
        output: Output::Concise,
        watch: &[],
        install: "uv add --dev pyright",
        signals: &["pyright", "[tool.pyright]", "pyrightconfig.json"],
        env: &[],
    },
    ToolDef {
        name: "mypy",
        lang: "python",
        job: "typecheck",
        unit: "pyproject.toml",
        bin: "mypy",
        args: &["--show-column-numbers", "--no-error-summary", "--no-pretty", "."],
        scoped: false,
        output: Output::Concise,
        watch: &[],
        install: "uv add --dev mypy",
        signals: &["mypy", "[tool.mypy]", "mypy.ini"],
        env: &[],
    },
    ToolDef {
        name: "ruff-format",
        lang: "python",
        job: "format",
        unit: "pyproject.toml",
        bin: "ruff",
        args: &["format", "--check", "--force-exclude", "--quiet", "{files}"],
        scoped: true,
        output: Output::ExitCode,
        watch: &[],
        install: "uv add --dev ruff",
        signals: &["ruff", "[tool.ruff]"],
        env: &[],
    },
    ToolDef {
        name: "pytest",
        lang: "python",
        job: "test",
        unit: "pyproject.toml",
        bin: "pytest",
        args: &["-q", "{files}"],
        scoped: true,
        output: Output::ExitCode,
        watch: &[],
        install: "uv add --dev pytest",
        signals: &["pytest", "[tool.pytest", "pytest.ini", "conftest.py"],
        env: &[],
    },
    ToolDef {
        name: "pytest-cov",
        lang: "python",
        job: "coverage",
        unit: "pyproject.toml",
        bin: "pytest",
        args: &["-q", "-p", "no:cacheprovider", "--cov", "--cov-report=lcov:{out}", "{files}"],
        scoped: true,
        output: Output::ExitCode,
        watch: &[],
        install: "uv add --dev pytest-cov",
        signals: &["pytest-cov", "coverage", "[tool.coverage"],
        env: &[],
    },
    // TypeScript / JavaScript
    ToolDef {
        name: "tsc",
        lang: "typescript",
        job: "typecheck",
        unit: "tsconfig.json",
        bin: "tsc",
        args: &["--noEmit", "--pretty", "false", "-p", "tsconfig.json"],
        scoped: false,
        output: Output::Paren,
        watch: &[
            "--noEmit",
            "--pretty",
            "false",
            "--watch",
            "--preserveWatchOutput",
            "--listFiles",
            "--watchFile",
            "useFsEventsOnParentDirectory",
            "--watchDirectory",
            "useFsEvents",
            "-p",
            "tsconfig.json",
        ],
        install: "pnpm add -D typescript",
        signals: &["typescript"],
        env: TSC_ENV,
    },
    ToolDef {
        name: "oxlint",
        lang: "typescript",
        job: "lint",
        unit: "package.json",
        bin: "oxlint",
        args: &["--format=unix", "{files}"],
        scoped: true,
        output: Output::Concise,
        watch: &[],
        install: "pnpm add -D oxlint",
        signals: &["oxlint", ".oxlintrc.json"],
        env: &[],
    },
    ToolDef {
        name: "oxfmt",
        lang: "typescript",
        job: "format",
        unit: "package.json",
        bin: "oxfmt",
        args: &["--check", "{files}"],
        scoped: true,
        output: Output::ExitCode,
        watch: &[],
        install: "pnpm add -D oxfmt",
        signals: &["oxfmt", ".oxfmtrc.json"],
        env: &[],
    },
    ToolDef {
        name: "biome",
        lang: "typescript",
        job: "lint",
        unit: "package.json",
        bin: "biome",
        args: &["lint", "--reporter=github", "{files}"],
        scoped: true,
        output: Output::Github,
        watch: &[],
        install: "pnpm add -D @biomejs/biome",
        signals: &["@biomejs/biome", "biome.json", "biome.jsonc"],
        env: &[],
    },
    ToolDef {
        name: "eslint",
        lang: "typescript",
        job: "lint",
        unit: "package.json",
        bin: "eslint",
        args: &["-f", "json", "{files}"],
        scoped: true,
        output: Output::EslintJson,
        watch: &[],
        install: "pnpm add -D eslint",
        signals: &["eslint", "eslint.config.js", "eslint.config.mjs", ".eslintrc.json", ".eslintrc.js"],
        env: &[],
    },
    ToolDef {
        name: "biome-format",
        lang: "typescript",
        job: "format",
        unit: "package.json",
        bin: "biome",
        args: &["format", "{files}"],
        scoped: true,
        output: Output::ExitCode,
        watch: &[],
        install: "pnpm add -D @biomejs/biome",
        signals: &["@biomejs/biome"],
        env: &[],
    },
    ToolDef {
        name: "prettier",
        lang: "typescript",
        job: "format",
        unit: "package.json",
        bin: "prettier",
        args: &["--check", "{files}"],
        scoped: true,
        output: Output::ExitCode,
        watch: &[],
        install: "pnpm add -D prettier",
        signals: &["prettier", ".prettierrc", ".prettierrc.json", "prettier.config.js"],
        env: &[],
    },
    ToolDef {
        name: "vitest",
        lang: "typescript",
        job: "test",
        unit: "package.json",
        bin: "vitest",
        args: &["run", "{files}"],
        scoped: true,
        output: Output::ExitCode,
        watch: &[],
        install: "pnpm add -D vitest",
        signals: &["vitest"],
        env: &[],
    },
    ToolDef {
        name: "vitest-cov",
        lang: "typescript",
        job: "coverage",
        unit: "package.json",
        bin: "vitest",
        args: &["run", "--coverage", "--coverage.reporter=lcov", "--coverage.reportsDirectory={outdir}", "{files}"],
        scoped: true,
        output: Output::ExitCode,
        watch: &[],
        install: "pnpm add -D vitest @vitest/coverage-v8",
        signals: &["@vitest/coverage-v8", "@vitest/coverage-istanbul"],
        env: &[],
    },
    ToolDef {
        name: "jest-cov",
        lang: "typescript",
        job: "coverage",
        unit: "package.json",
        bin: "jest",
        args: &["--coverage", "--coverageReporters=lcov", "--coverageDirectory={outdir}", "{files}"],
        scoped: true,
        output: Output::ExitCode,
        watch: &[],
        install: "pnpm add -D jest",
        signals: &["jest"],
        env: &[],
    },
    ToolDef {
        name: "jest",
        lang: "typescript",
        job: "test",
        unit: "package.json",
        bin: "jest",
        args: &["{files}"],
        scoped: true,
        output: Output::ExitCode,
        watch: &[],
        install: "pnpm add -D jest",
        signals: &["jest"],
        env: &[],
    },
    // Rust
    ToolDef {
        name: "cargo-check",
        lang: "rust",
        job: "typecheck",
        unit: "Cargo.toml",
        bin: "cargo",
        args: &["check", "--all-targets", "--message-format=json", "--quiet"],
        scoped: false,
        output: Output::CargoJson,
        watch: &[],
        install: "rustup default stable",
        signals: &["[package]", "[workspace]"],
        env: &[],
    },
    ToolDef {
        name: "clippy",
        lang: "rust",
        job: "lint",
        unit: "Cargo.toml",
        bin: "cargo",
        args: &["clippy", "--all-targets", "--message-format=json", "--quiet"],
        scoped: false,
        output: Output::CargoJson,
        watch: &[],
        install: "rustup component add clippy",
        signals: &["[package]", "[workspace]"],
        env: &[],
    },
    ToolDef {
        name: "rustfmt",
        lang: "rust",
        job: "format",
        unit: "Cargo.toml",
        bin: "cargo",
        args: &["fmt", "--check"],
        scoped: false,
        output: Output::ExitCode,
        watch: &[],
        install: "rustup component add rustfmt",
        signals: &["[package]", "[workspace]"],
        env: &[],
    },
    ToolDef {
        name: "cargo-test",
        lang: "rust",
        job: "test",
        unit: "Cargo.toml",
        bin: "cargo",
        args: &["test", "--quiet"],
        scoped: false,
        output: Output::ExitCode,
        watch: &[],
        install: "rustup default stable",
        signals: &["[package]", "[workspace]"],
        env: &[],
    },
    ToolDef {
        name: "cargo-llvm-cov",
        lang: "rust",
        job: "coverage",
        unit: "Cargo.toml",
        bin: "cargo",
        args: &["llvm-cov", "--lcov", "--output-path", "{out}"],
        scoped: false,
        output: Output::ExitCode,
        watch: &[],
        install: "cargo install cargo-llvm-cov && rustup component add llvm-tools-preview",
        signals: &["[package]", "[workspace]"],
        env: &[],
    },
    // C#
    ToolDef {
        name: "dotnet-build",
        lang: "csharp",
        job: "typecheck",
        unit: ".csproj",
        bin: "dotnet",
        args: &["build", "--nologo", "-v", "q", "-clp:NoSummary", "--no-restore"],
        scoped: false,
        output: Output::Paren,
        watch: &[],
        install: "install the .NET SDK (gm up --yes does)",
        signals: &[".csproj"],
        env: &[],
    },
    ToolDef {
        name: "dotnet-format",
        lang: "csharp",
        job: "format",
        unit: ".csproj",
        bin: "dotnet",
        args: &["format", "--verify-no-changes", "--no-restore"],
        scoped: false,
        output: Output::ExitCode,
        watch: &[],
        install: "install the .NET SDK (gm up --yes does)",
        signals: &[".csproj"],
        env: &[],
    },
    ToolDef {
        name: "dotnet-test",
        lang: "csharp",
        job: "test",
        unit: ".csproj",
        bin: "dotnet",
        args: &["test", "--nologo", "--no-restore"],
        scoped: false,
        output: Output::ExitCode,
        watch: &[],
        install: "install the .NET SDK (gm up --yes does)",
        signals: &["Microsoft.NET.Test.Sdk"],
        env: &[],
    },
    ToolDef {
        name: "dotnet-cov",
        lang: "csharp",
        job: "coverage",
        unit: ".csproj",
        bin: "dotnet",
        args: &["test", "--nologo", "--collect:XPlat Code Coverage", "--results-directory", "{outdir}"],
        scoped: false,
        output: Output::ExitCode,
        watch: &[],
        install: "dotnet add package coverlet.collector",
        signals: &["coverlet.collector"],
        env: &[],
    },
];

pub const JOBS: &[&str] = &["typecheck", "lint", "format", "test", "coverage"];

/// gittem's defaults for a language with nothing configured: fast and zero-config.
/// Test runners gittem doesn't run itself; a unit using one gets no default runner.
const OTHER_TEST_RUNNERS: &[&str] =
    &["@playwright/test", "mocha", "ava", "cypress", "@web/test-runner", "uvu", "tap", "nose2", "behave"];

pub fn default_tool(lang: &str, job: &str) -> Option<&'static str> {
    Some(match (lang, job) {
        ("python", "lint") => "ruff",
        ("python", "typecheck") => "ty",
        ("python", "format") => "ruff-format",
        ("typescript", "typecheck") => "tsc",
        ("typescript", "lint") => "oxlint",
        ("typescript", "format") => "oxfmt",
        ("rust", "typecheck") => "cargo-check",
        ("rust", "lint") => "clippy",
        ("rust", "format") => "rustfmt",
        ("rust", "test") => "cargo-test",
        ("rust", "coverage") => "cargo-llvm-cov",
        ("python", "test") => "pytest",
        ("python", "coverage") => "pytest-cov",
        ("typescript", "test") => "vitest",
        ("typescript", "coverage") => "vitest-cov",
        ("csharp", "typecheck") => "dotnet-build",
        ("csharp", "format") => "dotnet-format",
        ("csharp", "test") => "dotnet-test",
        ("csharp", "coverage") => "dotnet-cov",
        _ => return None,
    })
}

/// Whether project text mentions a signal: config files and sections as written, dependency names
/// as whole words (`ty` must not match `pretty`).
fn mentions(text: &str, signal: &str) -> bool {
    if signal.contains(['[', '.']) {
        return text.contains(signal);
    }
    let mut from = 0;
    while let Some(i) = text[from..].find(signal) {
        let a = from + i;
        let b = a + signal.len();
        let word = |c: char| c.is_alphanumeric() || c == '_' || c == '-' || c == '/' || c == '@';
        let before = text[..a].chars().next_back().is_none_or(|c| !word(c));
        let after = text[b..].chars().next().is_none_or(|c| !word(c));
        if before && after {
            return true;
        }
        from = b;
    }
    false
}

/// What CI and the pre-commit hooks run: the text of their files, without comments.
pub fn ci_text(root: &Path) -> String {
    let mut files: Vec<PathBuf> = std::fs::read_dir(root.join(".github/workflows"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "yml" || x == "yaml"))
        .collect();
    files.push(root.join(".pre-commit-config.yaml"));
    let text: String = files.iter().filter_map(|f| std::fs::read_to_string(f).ok()).collect::<Vec<_>>().join("\n");
    text.lines().filter(|l| !l.trim_start().starts_with('#')).flat_map(|l| [l, "\n"]).collect()
}

/// Whether what CI runs names a command: whole words, as [`ci_text`] reads it.
pub fn ci_runs(ci: &str, command: &str) -> bool {
    mentions(ci, command)
}

/// Whether a Python project's file depends on `tool`: a requirement in quotes, or a key with a
/// version as Poetry writes it. A `[tool.…]` section left behind doesn't count.
pub fn depends(pyproject: &str, tool: &str) -> bool {
    let re = format!(r#"(?m)["']{tool}(\s*[<>=~!\[;@]|["'])|^{tool}\s*=\s*["'{{]"#);
    regex::Regex::new(&re).is_ok_and(|r| r.is_match(pyproject))
}

/// The one of several type checkers a project shows signs of that it uses: the one CI or
/// pre-commit runs, else one it depends on, else the first.
pub fn in_use<'a>(root: &Path, units: &[String], found: &[&'a ToolDef]) -> Option<&'a ToolDef> {
    if found.len() < 2 {
        return found.first().copied();
    }
    let ci = ci_text(root);
    let projects: Vec<String> =
        units.iter().filter_map(|u| std::fs::read_to_string(root.join(u).join("pyproject.toml")).ok()).collect();
    let score = |t: &ToolDef| (ci_runs(&ci, t.bin), projects.iter().any(|p| depends(p, t.bin)));
    // The first of the best: `max_by_key` takes the last.
    found.iter().rev().copied().max_by_key(|t| score(t))
}

pub fn def(name: &str) -> Option<&'static ToolDef> {
    TOOLS.iter().find(|t| t.name == name)
}

/// `[tools]` in gittem.toml: language → job → tool name (or `off`).
#[derive(Debug, Default, Deserialize)]
struct ProjectFile {
    #[serde(default)]
    tools: BTreeMap<String, BTreeMap<String, String>>,
}

/// One tool resolved for the project: where it runs, and whether it's there.
#[derive(Debug, Clone, Serialize)]
pub struct Resolved {
    pub lang: String,
    pub job: String,
    pub tool: &'static str,
    /// configured | detected | default
    pub source: &'static str,
    /// Repo-relative folders it runs in ("" = the root).
    pub units: Vec<String>,
    /// The executable it would run, when found.
    pub path: Option<String>,
    /// The command that installs it: the project's own install when it already declares the tool.
    pub install: String,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Toolchain {
    pub tools: Vec<Resolved>,
    /// Languages found in the repo (by file count).
    pub languages: BTreeMap<String, usize>,
}

#[cfg(test)]
impl Toolchain {
    pub fn get(&self, lang: &str, job: &str) -> Option<&Resolved> {
        self.tools.iter().find(|t| t.lang == lang && t.job == job)
    }
}

/// Folders holding a unit's project file, repo-relative, skipping vendored and build folders.
pub fn find_units(root: &Path, unit: &str) -> Vec<String> {
    let mut out = Vec::new();
    let walker = ignore::WalkBuilder::new(root)
        .hidden(true)
        .max_depth(Some(6))
        .filter_entry(|e| !e.file_name().to_str().map(crate::index::skip_dir).unwrap_or(false))
        .build();
    for e in walker.flatten() {
        let name = e.file_name().to_string_lossy();
        let hit = if unit.starts_with('.') { name.ends_with(unit) } else { name == unit };
        if hit && e.file_type().is_some_and(|t| t.is_file()) {
            let dir = e
                .path()
                .parent()
                .and_then(|p| p.strip_prefix(root).ok())
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default();
            if !out.contains(&dir) {
                out.push(dir);
            }
        }
    }
    out.sort();
    out
}

/// The tool's executable for a unit: the unit's (or a parent's) .venv or node_modules, then PATH.
pub fn locate(root: &Path, unit: &str, bin: &str) -> Option<PathBuf> {
    let mut dir = root.join(unit);
    loop {
        for cand in [dir.join(".venv/bin").join(bin), dir.join("node_modules/.bin").join(bin)] {
            if cand.is_file() {
                return Some(cand);
            }
        }
        if dir == root || !dir.pop() || !dir.starts_with(root) {
            break;
        }
    }
    search_path().into_iter().map(|p| p.join(bin)).find(|p| p.is_file())
}

/// Where official installers put language tools for one user (uv, pnpm and node, the .NET SDK,
/// rustup), so a tool `gm up` just installed is found before the shell's PATH knows about it.
pub fn user_tool_dirs() -> Vec<PathBuf> {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else { return vec![] };
    let mut v =
        vec![home.join(".local/bin"), home.join(".cargo/bin"), home.join(".dotnet"), home.join(".dotnet/tools")];
    // pnpm 10 links tools into PNPM_HOME, pnpm 11+ into PNPM_HOME/bin.
    let pnpm = pnpm_home();
    v.push(pnpm.join("bin"));
    v.push(pnpm);
    v
}

pub fn pnpm_home() -> PathBuf {
    if let Some(p) = std::env::var_os("PNPM_HOME") {
        return p.into();
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    if cfg!(target_os = "macos") { home.join("Library/pnpm") } else { home.join(".local/share/pnpm") }
}

/// PATH, then the user tool folders not already on it.
pub fn search_path() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    for d in user_tool_dirs() {
        if !v.contains(&d) {
            v.push(d);
        }
    }
    v
}

/// The PATH value for commands gm runs: [`search_path`] joined.
pub fn path_env() -> std::ffi::OsString {
    std::env::join_paths(search_path()).unwrap_or_default()
}

/// What a unit's project files mention: dependencies and config sections.
fn unit_text(root: &Path, unit_dir: &str, lang: &str) -> String {
    let d = root.join(unit_dir);
    let mut s = String::new();
    let files: &[&str] = match lang {
        "python" => &[
            "pyproject.toml",
            "ruff.toml",
            "ty.toml",
            "mypy.ini",
            "pyrightconfig.json",
            "pytest.ini",
            "conftest.py",
            "requirements-dev.txt",
            "requirements.txt",
        ],
        "typescript" => &[
            "package.json",
            "biome.json",
            "biome.jsonc",
            "eslint.config.js",
            "eslint.config.mjs",
            ".eslintrc.json",
            ".eslintrc.js",
            ".prettierrc",
            ".prettierrc.json",
            "prettier.config.js",
        ],
        "rust" => &["Cargo.toml"],
        _ => &[],
    };
    for f in files {
        if let Ok(t) = std::fs::read_to_string(d.join(f)) {
            s.push_str(f);
            s.push('\n');
            s.push_str(&t);
            s.push('\n');
        }
    }
    if lang == "csharp"
        && let Ok(rd) = std::fs::read_dir(&d)
    {
        for e in rd.flatten() {
            if e.path().extension().is_some_and(|x| x == "csproj") {
                s.push_str(".csproj\n");
                s.push_str(&std::fs::read_to_string(e.path()).unwrap_or_default());
            }
        }
    }
    s
}

pub(crate) fn lang_of_index(name: &str) -> &'static str {
    match name {
        "python" => "python",
        "typescript" | "tsx" | "javascript" => "typescript",
        "rust" => "rust",
        "csharp" => "csharp",
        _ => "",
    }
}

/// Resolve the toolchain for a repository. `languages` is file counts per index language.
/// The unit's dependency manifest names the tool (it is declared, just not installed).
fn declares(root: &Path, unit: &str, def: &ToolDef) -> bool {
    let dir = root.join(unit);
    match def.unit {
        "package.json" | "pyproject.toml" => std::fs::read_to_string(dir.join(def.unit))
            .is_ok_and(|t| mentions(&t, def.bin) || def.signals.iter().any(|s| mentions(&t, s))),
        // A .NET project's packages (coverlet) and a Cargo project's tools come with its SDK and restore.
        ".csproj" | "Cargo.toml" => true,
        _ => false,
    }
}

/// How this project installs its declared dependencies, from its lockfile (looking up to the root).
fn project_install(root: &Path, unit: &str, lang: &str) -> String {
    let at = |p: &str, cmd: &str| if p.is_empty() { cmd.to_string() } else { format!("cd {p} && {cmd}") };
    match lang {
        "csharp" => return at(unit, "dotnet restore"),
        "rust" => return at(unit, "cargo fetch"),
        _ => {}
    }
    let locks: &[(&str, &str)] = match lang {
        "python" => &[
            ("uv.lock", "uv sync"),
            ("poetry.lock", "poetry install"),
            ("Pipfile.lock", "pipenv install --dev"),
            ("pyproject.toml", "uv sync"),
        ],
        _ => &[
            ("pnpm-lock.yaml", "pnpm install"),
            ("bun.lock", "bun install"),
            ("bun.lockb", "bun install"),
            ("yarn.lock", "yarn install"),
            ("package-lock.json", "npm install"),
        ],
    };
    let mut dir = root.join(unit);
    loop {
        for (lock, cmd) in locks {
            if dir.join(lock).is_file() {
                let at = dir.strip_prefix(root).ok().map(|p| p.to_string_lossy().to_string()).filter(|p| !p.is_empty());
                return match at {
                    Some(p) => format!("cd {p} && {cmd}"),
                    None => cmd.to_string(),
                };
            }
        }
        if dir == root || !dir.pop() {
            return "install the project's dependencies".into();
        }
    }
}

/// How this project adds a development dependency from npm, by its lockfile; npm without one.
fn adder(root: &Path, unit: &str, lang: &str) -> &'static str {
    let install = project_install(root, unit, lang);
    [("pnpm install", "pnpm add -D"), ("bun install", "bun add -d"), ("yarn install", "yarn add -D")]
        .iter()
        .find(|(i, _)| install.ends_with(i))
        .map_or("npm install -D", |(_, add)| add)
}

pub fn resolve(root: &Path, languages: &BTreeMap<String, usize>) -> Toolchain {
    let configured: ProjectFile = serde_yaml_ng::from_str(&crate::config::project(root, "tools")).unwrap_or_default();
    let mut langs: BTreeMap<String, usize> = BTreeMap::new();
    for (l, n) in languages {
        let g = lang_of_index(l);
        if !g.is_empty() {
            *langs.entry(g.to_string()).or_default() += n;
        }
    }
    let mut tools = Vec::new();
    let mut unit_cache: BTreeMap<&'static str, Vec<String>> = BTreeMap::new();
    for lang in langs.keys() {
        for job in JOBS {
            let set = configured.tools.get(lang.as_str()).and_then(|m| m.get(*job)).map(|s| s.trim().to_string());
            if set.as_deref() == Some("off") {
                continue;
            }
            let candidates: Vec<&'static ToolDef> = TOOLS.iter().filter(|t| t.lang == lang && t.job == *job).collect();
            let (def, source): (&ToolDef, &'static str) = if let Some(name) =
                set.as_deref().and_then(def).filter(|d| d.lang == lang && d.job == *job)
            {
                (name, "configured")
            } else {
                // Detected: a candidate the repo mentions, in any of its units.
                let found = candidates.iter().filter(|t| {
                    let units = unit_cache.entry(t.unit).or_insert_with(|| find_units(root, t.unit));
                    units.iter().any(|u| {
                        let txt = unit_text(root, u, lang);
                        t.signals.iter().any(|s| mentions(&txt, s))
                    })
                });
                let found: Vec<&'static ToolDef> =
                    found.copied().take(if *job == "typecheck" { 9 } else { 1 }).collect();
                let units = found.first().and_then(|t| unit_cache.get(t.unit)).cloned().unwrap_or_default();
                match in_use(root, &units, &found) {
                    Some(t) => (t, "detected"),
                    // Defaults only for a language the repo is built in (it has the project file).
                    None => match default_tool(lang, job).and_then(def) {
                        Some(d) if !unit_cache.entry(d.unit).or_insert_with(|| find_units(root, d.unit)).is_empty() => {
                            (d, "default")
                        }
                        _ => continue,
                    },
                }
            };
            let mut units = unit_cache.entry(def.unit).or_insert_with(|| find_units(root, def.unit)).clone();
            // Detected tools run only in the units that use them.
            // Detected and configured tools run in the units that use them (a configured tool no
            // unit mentions runs everywhere its project file is).
            if source != "default" {
                let using: Vec<String> = units
                    .iter()
                    .filter(|u| {
                        let txt = unit_text(root, u, lang);
                        def.signals.iter().any(|s| mentions(&txt, s))
                    })
                    .cloned()
                    .collect();
                if !using.is_empty() || source == "detected" {
                    units = using;
                }
            }
            // A Cargo workspace checks its members; a linter that takes files finds each file's
            // nearest config itself: keep only the outermost units.
            // A default test runner only where the unit has none of its own (Playwright, Jest, ...).
            if source == "default" && matches!(*job, "test" | "coverage") {
                units.retain(|u| {
                    let txt = unit_text(root, u, lang);
                    !OTHER_TEST_RUNNERS
                        .iter()
                        .chain(
                            TOOLS
                                .iter()
                                .filter(|t| t.lang == lang && t.job == "test" && t.name != def.name)
                                .flat_map(|t| t.signals.iter()),
                        )
                        .any(|s| mentions(&txt, s))
                });
                if units.is_empty() {
                    continue;
                }
            }
            if def.unit == "Cargo.toml" || def.scoped {
                let all = units.clone();
                units.retain(|u| !all.iter().any(|o| o != u && (o.is_empty() || u.starts_with(&format!("{o}/")))));
            }
            if units.is_empty() {
                units.push(String::new());
            }
            // Cargo subcommands are separate executables.
            let plugin = match def.name {
                "cargo-llvm-cov" => Some("cargo-llvm-cov"),
                "clippy" => Some("cargo-clippy"),
                _ => None,
            };
            let path = units
                .iter()
                .find_map(|u| locate(root, u, def.bin))
                .filter(|_| plugin.is_none_or(|p| locate(root, "", p).is_some()))
                .map(|p| p.to_string_lossy().to_string());
            let install = match units.iter().find(|u| path.is_none() && declares(root, u, def)) {
                Some(u) => project_install(root, u, lang),
                None => match def.install.strip_prefix("pnpm add -D ") {
                    Some(package) => {
                        let unit = units.first().map(String::as_str).unwrap_or("");
                        format!("{} {package}", adder(root, unit, lang))
                    }
                    None => def.install.to_string(),
                },
            };
            tools.push(Resolved {
                lang: lang.clone(),
                job: job.to_string(),
                tool: def.name,
                source,
                units,
                path,
                install,
            });
        }
    }
    Toolchain { tools, languages: langs }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_configured_and_defaults() {
        let t = std::env::temp_dir().join(format!("gm-tc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        std::fs::create_dir_all(t.join("web")).unwrap();
        std::fs::create_dir_all(t.join(".gittem")).unwrap();
        std::fs::write(t.join("pyproject.toml"), "[project]\nname='x'\n[dependency-groups]\ndev=['mypy']\n").unwrap();
        std::fs::write(t.join("web/package.json"), r#"{"devDependencies":{"typescript":"5","eslint":"9"}}"#).unwrap();
        std::fs::write(t.join("web/tsconfig.json"), "{}").unwrap();
        std::fs::write(t.join(".gittem/project.yaml"), "version: 1\ntools:\n  python:\n    lint: off\n").unwrap();
        let langs: BTreeMap<String, usize> = [("python".to_string(), 3), ("tsx".to_string(), 2)].into();
        let tc = resolve(&t, &langs);
        assert_eq!(tc.get("python", "typecheck").map(|r| (r.tool, r.source)), Some(("mypy", "detected")));
        assert!(tc.get("python", "lint").is_none(), "turned off in project.yaml");
        assert_eq!(tc.get("python", "format").map(|r| (r.tool, r.source)), Some(("ruff-format", "default")));
        let tsc = tc.get("typescript", "typecheck").unwrap();
        assert_eq!((tsc.tool, tsc.units.clone()), ("tsc", vec!["web".to_string()]));
        assert_eq!(tc.get("typescript", "lint").map(|r| r.tool), Some("eslint"));
        let _ = std::fs::remove_dir_all(&t);
    }
}

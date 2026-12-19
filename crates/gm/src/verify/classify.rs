//! What a step does: a `run:` script sorted into check, test, build, setup, env or CI-only, with
//! its installs taken out; a known action as the command it stands for.

use std::sync::LazyLock;

use regex::Regex;
use serde_yaml_ng::Mapping;

use super::expr::{Ctx, scalar, subst};

static INSTALL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(sudo\s+(-E\s+)?)?((apt(-get)?|brew|choco|yum|dnf|apk|snap|port|winget|pacman|zypper)\b|(python[0-9.]*\s+-m\s+)?pip[0-9.]*\s+install\b|uv\s+(pip\s+install|sync|venv|tool\s+install|python\s+install)\b|(pipx|poetry|pdm|hatch|rye|pipenv)\s+(install|sync|env\s+create)\b|(npm|pnpm|yarn|bun)\s+(ci|install|i|add)\b|yarn\s*$|(npm|pnpm)\s+(fetch|rebuild)\b|corepack\b|(npx|pnpm|yarn|bunx)\s+(exec\s+)?playwright\s+install|rustup\b|cargo\s+(install|binstall|fetch)\b|go\s+(install|get|mod\s+(download|tidy))\b|(gem|bundle)\s+install\b|bundle\s*$|(conda|mamba|micromamba)\s|(curl|wget)\s|nvm\s|choco\s|Install-|dotnet\s+(restore|tool\s+install)\b|composer\s+install\b|(pnpm|npm)\s+(env|runtime)\s+(use|set|add)\b|(nvm|fnm|volta|asdf|mise|pyenv|rbenv|goenv|sdk|jabba)\s+(use|install|global|local|pin|set|default)\b|corepack\s+(enable|prepare|use)\b|\S+\s+(-g|--global)\s*$|npm\s+(i|install)\s+(-g|--global)\b)",
    )
    .unwrap()
});
/// Variables set for one command, before it: `A=1 B=2 cmd`.
static ASSIGNS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:[A-Za-z_][A-Za-z0-9_]*=\S*\s+)+").unwrap());
static NOISE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(echo|printf|export|cd|pushd|popd|mkdir|ls|cat|which|type|env|set|unset|ulimit|sleep|df|du|free|nproc|uname|date|pwd|true|git\s+(config|fetch|submodule|log|status|--version)|[A-Za-z_][A-Za-z0-9_]*=\S*$|\S+\s+(--version|-V|version)$)\b").unwrap()
});
static CHECK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(ruff|flake8|pylint|mypy|dmypy|pyright|basedpyright|black|isort|bandit|codespell|typos|yamllint|shellcheck|hadolint|actionlint|markdownlint|eslint|prettier|biome|oxlint|stylelint|tsc|vue-tsc|svelte-check|clippy|rustfmt|gofmt|goimports|golangci-lint|staticcheck|govulncheck|pre-commit|prek|lint|lint:\S+|typecheck|type-check|check-types|fmt|format|vet|deny|machete|taplo|zizmor|ty\s+check)\b").unwrap()
});
static BUILD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(cargo\s+(build|check|doc|hack)|go\s+build|make|cmake|ninja|bazel|meson|npm\s+run\s+build|pnpm\s+(run\s+)?build|yarn\s+(run\s+)?build|bun\s+run\s+build|vite\s+build|python[0-9.]*\s+-m\s+build|mvn|gradle|\./gradlew|dotnet\s+build|maturin|tsc\s+(-b|--build))\b").unwrap()
});
static CI_ONLY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"((^|\s)--?publish\b|\bdeploy\b|\bgh\s|\bgit\s+(push|commit|tag)\b|\b(docker|podman|buildah)\b|\b(twine|npm|pnpm|yarn|cargo)\s+publish\b|\bcodecov\b|\bcoveralls\b|\bsentry-cli\b|\b(aws|gcloud|az|kubectl|helm|terraform|vercel|netlify|firebase|wrangler)\s|::(set-output|add-mask|save-state)|\$\{?GITHUB_(TOKEN|EVENT_PATH|REF|SHA|RUN_ID)\b)").unwrap()
});

/// A script's simple commands, by line and by `&&`: continuation lines joined, comments out.
pub(super) fn lines(script: &str) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for l in script.lines() {
        let t = l.trim();
        if let Some(c) = t.strip_suffix('\\') {
            cur.push_str(c);
            cur.push(' ');
            continue;
        }
        cur.push_str(t);
        let line = std::mem::take(&mut cur);
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        out.push(line.split(" && ").map(|s| s.trim().to_string()).collect());
    }
    if !cur.trim().is_empty() {
        out.push(vec![cur.trim().to_string()]);
    }
    out
}

/// A shell script that's more than one simple command per line: dropping a line could break it.
pub(super) fn compound(script: &str) -> bool {
    script.contains("<<")
        || lines(script).iter().flatten().any(|c| {
            let w = c.split_whitespace().next().unwrap_or("");
            matches!(
                w,
                "if" | "then"
                    | "else"
                    | "elif"
                    | "fi"
                    | "for"
                    | "while"
                    | "until"
                    | "do"
                    | "done"
                    | "case"
                    | "esac"
                    | "function"
                    | "{"
                    | "}"
            ) || c.ends_with('{')
                || c.ends_with("()")
        })
}

static INSTALLPKG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s--installpkg(=|\s+)(`[^`]*`|\$\([^)]*\)|\S+)").unwrap());

/// A script as it runs here: `tox --installpkg dist/…` installs what another job built and
/// uploaded; here tox builds the package itself.
pub(super) fn localize(script: &str) -> String {
    INSTALLPKG.replace_all(script, "").into_owned()
}

/// What a `run:` script does, and the script without its installs (unless `setup`).
pub(super) fn classify(script: &str, setup: bool) -> (&'static str, String, Vec<String>) {
    let ls = lines(script);
    let cmds: Vec<&String> = ls.iter().flatten().collect();
    // `UV_PYTHON_VERSION=3.12 uv sync` installs too.
    let install = |c: &str| INSTALL.is_match(ASSIGNS.replace(c, "").as_ref());
    let env_only = !cmds.is_empty()
        && cmds.iter().all(|c| {
            (c.starts_with("echo ") || c.starts_with("printf "))
                && (c.contains("GITHUB_ENV") || c.contains("GITHUB_PATH"))
                || (NOISE.is_match(c) && !install(c))
        });
    let kind = if cmds.is_empty() {
        "setup"
    } else if env_only && cmds.iter().any(|c| c.contains("GITHUB_ENV") || c.contains("GITHUB_PATH")) {
        // It only sets variables for the steps after it: harmless, and they may need them.
        "env"
    } else if cmds.iter().any(|c| crate::context_cli::is_test_command(c)) {
        "test"
    } else if cmds.iter().all(|c| install(c) || NOISE.is_match(c)) {
        "setup"
    } else if cmds.iter().any(|c| CI_ONLY.is_match(c))
        || script.contains("GITHUB_OUTPUT") && cmds.iter().all(|c| NOISE.is_match(c) || c.contains("GITHUB_"))
    {
        "ci"
    } else if script.contains("GITHUB_OUTPUT") && !cmds.iter().any(|c| CHECK.is_match(c) || BUILD.is_match(c)) {
        // It computes outputs for other jobs.
        "ci"
    } else if cmds.iter().any(|c| CHECK.is_match(c) && !install(c)) {
        "check"
    } else if cmds.iter().any(|c| BUILD.is_match(c)) {
        "build"
    } else {
        "run"
    };
    if setup || kind == "setup" || !cmds.iter().any(|c| install(c)) {
        return (kind, script.to_string(), Vec::new());
    }
    let dropped: Vec<String> = cmds.iter().filter(|c| install(c)).map(|c| c.to_string()).collect();
    if compound(script) {
        // Can't take the installs out without breaking it: run it whole only on request.
        return (kind, script.to_string(), dropped);
    }
    let kept: Vec<String> = ls
        .iter()
        .map(|l| l.iter().filter(|c| !install(c)).cloned().collect::<Vec<_>>().join(" && "))
        .filter(|l| !l.is_empty())
        .collect();
    (kind, kept.join("\n"), dropped)
}

/// What an action does, as a command when it's a known checker.
pub(super) fn action(
    uses: &str,
    with: Option<&Mapping>,
    c: &Ctx,
    changed: &[String],
) -> (&'static str, Option<String>, String) {
    let name = uses.split('@').next().unwrap_or(uses).to_lowercase();
    let arg = |k: &str| {
        with.and_then(|w| w.get(k)).and_then(scalar).and_then(|v| subst(&v, c).ok()).filter(|v| !v.trim().is_empty())
    };
    let cmd = |s: String| ("check", Some(s), String::new());
    match name.as_str() {
        "astral-sh/ruff-action" | "chartboost/ruff-action" => {
            cmd(format!("ruff {} {}", arg("args").unwrap_or_else(|| "check".into()), arg("src").unwrap_or_default())
                .trim()
                .to_string())
        }
        "golangci/golangci-lint-action" => {
            cmd(format!("golangci-lint run {}", arg("args").unwrap_or_default()).trim().to_string())
        }
        "pre-commit/action" => {
            let extra = arg("extra_args").unwrap_or_else(|| "--all-files".into());
            let files: Vec<String> = changed.iter().map(|f| crate::impact::shell_quote(f)).collect();
            let narrowed = if extra.trim() == "--all-files" && !files.is_empty() {
                format!("--files {}", files.join(" "))
            } else {
                extra
            };
            cmd(format!("pre-commit run --show-diff-on-failure {narrowed}"))
        }
        "psf/black" => cmd(format!(
            "black {} {}",
            arg("options").unwrap_or_else(|| "--check --diff".into()),
            arg("src").unwrap_or_else(|| ".".into())
        )),
        "isort/isort-action" => cmd("isort --check-only --diff .".into()),
        "crate-ci/typos" => cmd("typos".into()),
        "codespell-project/actions-codespell" => cmd("codespell".into()),
        "jakebailey/pyright-action" => {
            cmd(format!("pyright {}", arg("project").map(|p| format!("-p {p}")).unwrap_or_default()).trim().to_string())
        }
        "actions-rs/cargo" => {
            let s = format!(
                "cargo {} {}",
                arg("command").unwrap_or_else(|| "build".into()),
                arg("args").unwrap_or_default()
            )
            .trim()
            .to_string();
            let (kind, s, _) = classify(&s, true);
            (kind, Some(s), String::new())
        }
        _ if super::filters::known_action(&name) => {
            ("setup", None, format!("its outputs are worked out here from the changed files ({uses})"))
        }
        n if n.starts_with("actions/checkout")
            || n.starts_with("actions/setup-")
            || n.starts_with("actions/cache")
            || n.ends_with("rust-toolchain")
            || n.ends_with("rust-cache")
            || n.contains("install-action")
            || n.contains("setup-")
            || n.ends_with("/toolchain") =>
        {
            ("setup", None, format!("sets up the runner ({uses})"))
        }
        _ => ("ci", None, format!("runs the action {uses}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::verify::run::DIFF_CHECK;

    #[test]
    fn scripts_are_sorted_by_what_they_do() {
        assert_eq!(classify("pip install -e .[test]\npip install pytest", false).0, "setup");
        let (k, s, dropped) = classify("pip install -e .\npytest -q tests", false);
        assert_eq!((k, s.as_str()), ("test", "pytest -q tests"));
        assert_eq!(dropped, vec!["pip install -e ."]);
        assert_eq!(classify("ruff check .", false).0, "check");
        assert_eq!(classify("cargo clippy --all-targets -- -D warnings", false).0, "check");
        assert_eq!(classify("cargo build --release", false).0, "build");
        assert_eq!(classify("docker build -t x .", false).0, "ci");
        assert_eq!(classify("echo \"v=1\" >> $GITHUB_OUTPUT", false).0, "setup");
        assert_eq!(classify("echo \"X=1\" >> $GITHUB_ENV", false).0, "env");
        assert_eq!(classify("python scripts/check_docs.py", false).0, "run");
        assert_eq!(classify("npm ci && npm test", false).1, "npm test");
        assert_eq!(classify("pnpm runtime set node 24 -g", false).0, "setup");
        assert_eq!(classify("corepack enable", false).0, "setup");
        assert_eq!(classify("UV_PYTHON_VERSION=3.12 uv sync --frozen", false).0, "setup");
        assert_eq!(
            DIFF_CHECK.replace_all("pnpm format && git diff --exit-code", |c: &regex::Captures| format!(
                "git diff{} SNAP",
                &c[1]
            )),
            "pnpm format && git diff --exit-code SNAP"
        );
    }
}

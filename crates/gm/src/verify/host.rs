//! What this machine's tools can't do that CI's runner can: GitHub's Linux runners have GNU
//! coreutils, sed, grep and make 4, and a Mac has BSD tools and make 3.81. A step that needs them
//! is an environment mismatch here, not a failure of the change: found in its script before it
//! runs, or in its output after it fails.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use regex::Regex;

use super::MISMATCH;

/// What the tools a script names are, here.
pub(super) trait Tools {
    /// Whether `tool` is on PATH.
    fn has(&self, tool: &str) -> bool;
    /// Whether `tool --version` says it's GNU's.
    fn gnu(&self, tool: &str) -> bool;
    /// `make`'s major version.
    fn make_major(&self) -> Option<u32>;
}

/// This machine's tools, each asked once.
pub(super) struct Here;

static ASKED: LazyLock<Mutex<HashMap<String, Option<String>>>> = LazyLock::new(Default::default);

/// `tool --version`'s output, or None when it isn't on PATH.
fn version(tool: &str) -> Option<String> {
    let mut asked = ASKED.lock().unwrap_or_else(|e| e.into_inner());
    asked
        .entry(tool.to_string())
        .or_insert_with(|| {
            let o =
                std::process::Command::new(tool).arg("--version").stdin(std::process::Stdio::null()).output().ok()?;
            Some(format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
        })
        .clone()
}

impl Tools for Here {
    fn has(&self, tool: &str) -> bool {
        version(tool).is_some()
    }
    fn gnu(&self, tool: &str) -> bool {
        version(tool).is_some_and(|v| v.contains("GNU") && !v.contains("BSD"))
    }
    fn make_major(&self) -> Option<u32> {
        let v = version("make")?;
        let n = v.split_whitespace().skip_while(|w| *w != "Make").nth(1)?;
        n.split('.').next()?.parse().ok()
    }
}

/// A command word: at the start, or after a separator or `$(`.
const AT: &str = r"(?:^|[\s;&|(`]|\$\()";

static NEEDS_COREUTILS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"{AT}(nproc|timeout|sha256sum|realpath|tac|numfmt)\b")).unwrap());
static MAKE_FLAGS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r"{AT}make\b[^;&|\n]*?\s(--output-sync\S*|-O\w*|--shuffle\S*|--jobserver-style\S*)")).unwrap()
});
/// `sed -i` with no suffix: GNU's way; BSD sed takes the next word as the suffix.
static SED_I: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r#"{AT}sed\s+(?:-[A-Za-z]+\s+)*-[A-Za-z]*i(?:\s+([^\s]+)|$)"#)).unwrap());
static GREP_P: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"{AT}grep\s+(?:-[A-Za-z]+\s+)*-[A-Za-z]*P")).unwrap());
static DATE_D: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"{AT}date\s+(?:[-+]\S+\s+)*(?:-d|--date)\b")).unwrap());
static STAT_C: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"{AT}stat\s+(?:-\S+\s+)*(?:-c|--format|--printf)\b")).unwrap());
static FIND_PRINTF: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"{AT}find\b[^;&|\n]*\s-printf\b")).unwrap());

/// Why `script` can't run here as CI runs it, if it can't.
pub(super) fn mismatch(script: &str, t: &dyn Tools) -> Option<String> {
    let lines: Vec<&str> =
        script.lines().map(str::trim).filter(|l| !l.starts_with('#') && !l.starts_with("echo ")).collect();
    let text = lines.join("\n");
    for c in NEEDS_COREUTILS.captures_iter(&text) {
        let tool = &c[1];
        if !t.has(tool) {
            return Some(format!(
                "{MISMATCH}: `{tool}` isn't installed here (CI's runner has it from GNU coreutils; on macOS, `brew install coreutils`)"
            ));
        }
    }
    if let Some(c) = MAKE_FLAGS.captures(&text)
        && let Some(m) = t.make_major().filter(|m| *m < 4)
    {
        return Some(format!(
            "{MISMATCH}: `make {}` needs GNU make 4 or later, and make here is {m}.x (on macOS, `brew install make` gives `gmake`)",
            &c[1]
        ));
    }
    if let Some(c) = SED_I.captures(&text) {
        let next = c.get(1).map(|m| m.as_str()).unwrap_or("");
        if !matches!(next, "''" | "\"\"") && !t.gnu("sed") {
            return Some(format!(
                "{MISMATCH}: `sed -i` without a suffix is GNU sed's, and sed here is BSD's (it needs `-i ''`; on macOS, `brew install gnu-sed`)"
            ));
        }
    }
    let gnu_only = [
        (&*GREP_P, "grep", "`grep -P`", "grep"),
        (&*DATE_D, "date", "`date -d`", "coreutils"),
        (&*STAT_C, "stat", "`stat -c`", "coreutils"),
        (&*FIND_PRINTF, "find", "`find -printf`", "findutils"),
    ];
    for (re, tool, what, brew) in gnu_only {
        if re.is_match(&text) && !t.gnu(tool) {
            return Some(format!(
                "{MISMATCH}: {what} is GNU {tool}'s, and {tool} here isn't (on macOS, `brew install {brew}`)"
            ));
        }
    }
    None
}

/// Why a step that failed failed for want of a tool or flag, from its output.
pub(super) fn failed_for(output: &str) -> Option<String> {
    static SIGNS: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
        [
            (
                r"(?m)(?:^|: )(nproc|timeout|sha256sum|realpath|tac|numfmt): (?:command )?not found|command not found: (nproc|timeout|sha256sum|realpath|tac|numfmt)\b",
                "a GNU coreutils command isn't installed here",
            ),
            (r"make(?:\[\d+\])?: (?:unrecognized option|invalid option -- O|unknown option).*", "make here is older than GNU make 4"),
            (r#"(?m)^sed: 1: ".*": (?:invalid command code|extra characters|unterminated)"#, "sed here is BSD's, and the step uses GNU sed's `-i`"),
            (r"grep: invalid option -- P", "grep here is BSD's, which has no `-P`"),
            (r"date: illegal option -- d", "date here is BSD's, which has no `-d`"),
            (r"stat: illegal option -- c", "stat here is BSD's, which has no `-c`"),
            (r"find: -printf: unknown primary or operator", "find here is BSD's, which has no `-printf`"),
        ]
        .into_iter()
        .map(|(p, w)| (Regex::new(p).unwrap(), w))
        .collect()
    });
    let (re, what) = SIGNS.iter().find(|(re, _)| re.is_match(output))?;
    let line = re.find(output).map(|m| m.as_str().trim().to_string()).unwrap_or_default();
    Some(format!("{MISMATCH}: {what} (`{line}`)"))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Mac;
    impl Tools for Mac {
        fn has(&self, tool: &str) -> bool {
            !matches!(tool, "nproc" | "timeout")
        }
        fn gnu(&self, _: &str) -> bool {
            false
        }
        fn make_major(&self) -> Option<u32> {
            Some(3)
        }
    }

    struct Linux;
    impl Tools for Linux {
        fn has(&self, _: &str) -> bool {
            true
        }
        fn gnu(&self, _: &str) -> bool {
            true
        }
        fn make_major(&self) -> Option<u32> {
            Some(4)
        }
    }

    #[test]
    fn gnu_only_tooling_is_a_mismatch_on_a_mac() {
        let on_mac = |s: &str| mismatch(s, &Mac);
        let w = on_mac(r#"make -j"$(nproc)" --output-sync=target lint"#).unwrap();
        assert!(w.starts_with("environment mismatch: `nproc` isn't installed here"), "{w}");
        let w = on_mac("make -j8 --output-sync=target lint").unwrap();
        assert!(w.contains("needs GNU make 4") && w.contains("3.x"), "{w}");
        assert!(on_mac("make -j8 lint").is_none());
        assert!(on_mac("gmake -j8 --output-sync=target lint").is_none(), "gmake is GNU make");
        assert!(on_mac("sed -i 's/a/b/' f.txt").unwrap().contains("`sed -i`"));
        assert!(on_mac("sed -i -e 's/a/b/' f.txt").is_some());
        assert!(on_mac("sed -i '' 's/a/b/' f.txt").is_none(), "BSD's own form");
        assert!(on_mac("sed -i.bak 's/a/b/' f.txt").is_none(), "a suffix works with both");
        assert!(on_mac("sed -n 's/a/b/p' f.txt").is_none());
        assert!(on_mac(r#"grep -oP '\d+' f"#).unwrap().contains("`grep -P`"));
        assert!(on_mac("date -d yesterday +%F").is_some());
        assert!(on_mac("date +%F").is_none());
        assert!(on_mac("timeout 900 make diff").unwrap().contains("`timeout`"));
        assert!(on_mac("echo use nproc to count").is_none(), "a message, not a command");
        for s in ["make -j\"$(nproc)\" --output-sync=target lint", "sed -i 's/a/b/' f", "grep -P x f"] {
            assert!(mismatch(s, &Linux).is_none(), "{s}");
        }
    }

    #[test]
    fn a_failure_for_want_of_a_tool_is_a_mismatch() {
        let w = failed_for("bash: line 1: nproc: command not found\nmake: *** [lint] Error 1").unwrap();
        assert!(w.starts_with("environment mismatch: a GNU coreutils command"), "{w}");
        assert!(
            failed_for("make: unrecognized option `--output-sync=target'").unwrap().contains("older than GNU make 4")
        );
        assert!(failed_for("sed: 1: \"f.txt\": invalid command code f").unwrap().contains("BSD"));
        assert!(failed_for("FAILED tests/test_a.py::test_x - assert 1 == 2").is_none());
    }
}

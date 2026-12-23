//! What each kind of failure is told, and what is left alone.

use super::ports::{Holder, taken_by};
use super::*;

/// A checkout with these files, removed at the end of the test.
struct Repo(PathBuf);

impl Repo {
    fn new(files: &[(&str, &str)]) -> Repo {
        let t = std::env::temp_dir().join(format!("gm-cmdfail-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&t).unwrap();
        crate::git::run(&t, &["init", "-q", "-b", "main"]).unwrap();
        for (p, text) in files {
            let f = t.join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, text).unwrap();
        }
        crate::git::run(&t, &["add", "-A"]).unwrap();
        Repo(t.canonicalize().unwrap())
    }

    fn hint(&self, dir: &str, command: &str, output: &str) -> Option<String> {
        hint(&self.0, &self.0.join(dir), command, output).map(|h| h.text)
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn finds_the_folder_a_script_is_in() {
    let r = Repo::new(&[
        ("package.json", r#"{"scripts":{"lint":"x"}}"#),
        ("web/package.json", r#"{"scripts":{"test:unit":"vitest","build":"vite build"}}"#),
        ("web/pnpm-lock.yaml", ""),
    ]);
    let said = r.hint("", "pnpm build", "ERR_PNPM_NO_SCRIPT  Missing script: build").unwrap();
    assert_eq!(said, "The `build` script is in `web/package.json`: `cd web && pnpm run build`.");
    let said = r.hint("web", "npm test", "npm error Missing script: \"test\"").unwrap();
    assert_eq!(said, "`web/package.json` has no `test` script; it has `test:unit`.");
    assert_eq!(r.hint("", "npm run deploy", "npm error Missing script: \"deploy\""), None, "nowhere: nothing to add");
}

#[test]
fn finds_the_project_file_and_the_path() {
    let r = Repo::new(&[
        ("server/Cargo.toml", "[package]"),
        ("server/src/books.rs", ""),
        ("server/src/index.rs", ""),
        ("a/index.rs", ""),
        ("b/index.rs", ""),
        ("c/index.rs", ""),
    ]);
    let said = r.hint("", "cargo build", "error: could not find `Cargo.toml` in `/x` or any parent directory").unwrap();
    assert!(said.contains("`server/`: start the command with `cd server &&`"), "{said}");
    let gone = |p: &str| format!("cat: {p}: No such file or directory");
    let said = r.hint("server", "cat server/src/books.rs", &gone("server/src/books.rs")).unwrap();
    assert!(said.contains("ran in `server/`, so `server/src/books.rs` is `src/books.rs`"), "{said}");
    let said = r.hint("", "cat src/books.rs", &gone("src/books.rs")).unwrap();
    assert!(said.contains("`books.rs` is at `server/src/books.rs`"), "{said}");
    assert_eq!(r.hint("", "cat index.rs", &gone("index.rs")), None, "a common name says nothing");
    assert_eq!(r.hint("", "./run.sh", &gone("src/books.rs")), None, "the agent didn't write that path");
    assert_eq!(r.hint("", "cat /etc/nope.conf", &gone("/etc/nope.conf")), None);
}

#[test]
fn names_the_tool_the_project_has() {
    let r = Repo::new(&[
        ("uv.lock", "[[package]]\nname = \"pytest\"\n"),
        ("web/package.json", r#"{"devDependencies":{"vite":"7"}}"#),
        ("web/pnpm-lock.yaml", ""),
        ("site/package.json", "{}"),
        ("site/pnpm-lock.yaml", ""),
        ("site/node_modules/.bin/astro", ""),
    ]);
    let said = r.hint("", "pytest -q tests", "zsh: command not found: pytest").unwrap();
    assert!(said.ends_with("`uv run pytest -q tests`."), "{said}");
    let said = r.hint("", "uv run pytest", "error: Failed to spawn: `pytest`").unwrap();
    assert!(said.contains("uv sync"), "not what it just ran: {said}");
    let said = r.hint("site", "astro build", "sh: 1: astro: not found").unwrap();
    assert!(said.contains("`pnpm exec astro build`"), "{said}");
    let said = r.hint("web", "vite build", "bash: line 1: vite: command not found").unwrap();
    assert!(said.contains("`pnpm install`"), "{said}");
    let said = r.hint("web", "node a.js", "Error: Cannot find module 'vite'").unwrap();
    assert!(said.contains("lists `vite`") && said.contains("`pnpm install`"), "{said}");
    let said = r.hint("", "python3 -m app", "ModuleNotFoundError: No module named 'httpx'").unwrap();
    assert!(said.contains("`uv run python3 -m app`"), "{said}");
    let said = r.hint("web", "npm ci", "npm error code EUSAGE").unwrap();
    assert!(said.contains("managed with pnpm, not npm"), "{said}");
    assert_eq!(r.hint("", "frobnicate", "zsh: command not found: frobnicate"), None);
}

#[test]
fn says_who_has_the_port_and_which_service_to_start() {
    let r = Repo::new(&[("infra/docker-compose.yml", "services:\n  db:\n    ports: ['54329:5432']\n")]);
    let f = Failure::read(&r.0, &r.0, "node server.js", "Error: listen EADDRINUSE: address already in use :::3000");
    let by = |dir: PathBuf| taken_by(&f, 3000, &Holder { pid: 42, name: "node".into(), dir: Some(dir) }).text;
    assert!(by(r.0.clone()).contains("`kill 42`"));
    assert!(by(std::env::temp_dir()).contains("use another port"));
    let refused = "connection to server at \"127.0.0.1\", port 54329 failed: Connection refused";
    let said = r.hint("", "psql", refused).unwrap();
    assert!(said.contains("`db`'s in `infra/docker-compose.yml`") && said.contains("up -d db`"), "{said}");
    assert_eq!(r.hint("", "psql", &refused.replace("54329", "5999")), None);
}

#[test]
fn says_nothing_about_ordinary_failures() {
    let r = Repo::new(&[("Cargo.toml", ""), ("package.json", "{}"), ("pnpm-lock.yaml", "")]);
    for (cmd, out) in [
        ("cargo build", "error[E0308]: mismatched types\n --> src/a.rs:3:5"),
        ("grep -rn x src", ""),
        ("git push", "error: failed to push some refs"),
        ("pnpm lint", "src/a.ts 3:1 error unexpected any"),
        ("curl localhost:9", "curl: (7) Failed to connect to localhost port 9"),
    ] {
        assert_eq!(r.hint("", cmd, out), None, "{cmd}");
    }
}

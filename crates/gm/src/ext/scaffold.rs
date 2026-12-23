//! `gm ext new`: a working extension to start from, in Python or TypeScript, with tests and a
//! guide for the agent that will write it. Both use only what comes with the language.

use std::path::{Path, PathBuf};

use anyhow::{Result, bail};

use super::{FOLDER, MANIFEST, manifest};

#[derive(clap::ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Python,
    Typescript,
}

struct Stub {
    command: &'static str,
    run_tests: &'static str,
    main: (&'static str, &'static str),
    test: (&'static str, &'static str),
}

impl Lang {
    fn stub(self) -> Stub {
        match self {
            Lang::Python => Stub {
                command: "[python3, main.py]",
                run_tests: "python3 -m unittest",
                main: ("main.py", include_str!("stubs/main.py")),
                test: ("test_main.py", include_str!("stubs/test_main.py")),
            },
            Lang::Typescript => Stub {
                command: "[node, main.ts]",
                run_tests: "node --test",
                main: ("main.ts", include_str!("stubs/main.ts")),
                test: ("main.test.ts", include_str!("stubs/main.test.ts")),
            },
        }
    }

    pub fn run_tests(self) -> &'static str {
        self.stub().run_tests
    }
}

/// Write the files of a new extension, and return its folder.
pub fn new(checkout: &Path, id: &str, lang: Lang, description: &str) -> Result<PathBuf> {
    if !manifest::valid_id(id) {
        bail!("`{id}` can't be an extension's id: use lowercase letters, digits, `-` and dots, like bookshop.orders");
    }
    // It ends up in comments and YAML, on one line.
    let description = description.split_whitespace().collect::<Vec<_>>().join(" ").replace(['"', '\\'], "'");
    let description = description.trim_end_matches('.');
    if description.is_empty() {
        bail!("say what it is for with --description");
    }
    let dir = checkout.join(FOLDER).join(id);
    if dir.exists() {
        bail!("{FOLDER}/{id} exists already");
    }
    let s = lang.stub();
    let yaml = format!(
        "id: {id}\nversion: 0.1.0\ndescription: \"{description}\"\nruntime:\n  command: {}   # runs in this folder\npermissions:            # what it needs; a person reads this before trusting it\n  network: []           # hosts, like api.bookshop.example\n  secrets: []           # names from .gittem/secrets.yaml\n  repo: none            # none, read or write\nagent:\n  approval: {{}}          # tools a person approves each time an agent calls them: {{ deploy: required }}\n",
        s.command
    );
    let fill = |t: &str| {
        t.replace("{id}", id)
            .replace("{description}", description)
            .replace("{main}", s.main.0)
            .replace("{test}", s.test.0)
            .replace("{run_tests}", s.run_tests)
    };
    std::fs::create_dir_all(&dir)?;
    let files = [
        (MANIFEST, yaml),
        (s.main.0, fill(s.main.1)),
        (s.test.0, fill(s.test.1)),
        ("AGENTS.md", fill(include_str!("stubs/AGENTS.md"))),
        (".gitignore", "__pycache__/\nnode_modules/\n".into()),
    ];
    for (name, text) in files {
        std::fs::write(dir.join(name), text)?;
    }
    Ok(dir)
}

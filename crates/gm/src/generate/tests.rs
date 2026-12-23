//! Generators on scratch repositories: order, staleness, the check, what is recognized.

use std::path::PathBuf;

use super::run::Ask;
use super::*;

/// A repository with `files` committed on `main` and a branch `work` checked out.
struct Repo(PathBuf);

impl Repo {
    fn new(name: &str, files: &[(&str, &str)]) -> Repo {
        let dir = std::env::temp_dir().join(format!("gm-generate-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let r = Repo(dir.canonicalize().unwrap());
        r.git(&["init", "-q", "-b", "main"]);
        r.git(&["config", "user.email", "t@example.invalid"]);
        r.git(&["config", "user.name", "t"]);
        files.iter().for_each(|(p, t)| r.write(p, t));
        r.commit();
        r.git(&["checkout", "-q", "-b", "work"]);
        r
    }

    fn git(&self, args: &[&str]) -> String {
        crate::git::run(&self.0, args).unwrap()
    }

    fn commit(&self) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", "x"]);
    }

    fn write(&self, p: &str, t: &str) {
        std::fs::create_dir_all(self.0.join(p).parent().unwrap()).unwrap();
        std::fs::write(self.0.join(p), t).unwrap();
    }

    fn read(&self, p: &str) -> String {
        std::fs::read_to_string(self.0.join(p)).unwrap_or_default()
    }

    fn all(&self) -> Vec<Ready> {
        load(&self.0, &Files::read(&self.0), false).unwrap().generators
    }

    fn go(&self, mode: Mode, names: &[&str]) -> Report {
        let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
        run(&self.0, &self.all(), &Ask { mode, names: &names, all: false, base: None }, &|_| {}).unwrap()
    }

    /// Each generator and its state.
    fn states(&self, mode: Mode) -> Vec<(String, &'static str)> {
        self.go(mode, &[]).generators.into_iter().map(|o| (o.name, o.status)).collect()
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `client` is declared first and reads what `schema` writes.
const TWO: &str = "generators:
  - name: client
    run: mkdir -p client && sed 's/^/client of /' api/schema.txt > client/api.txt
    inputs: [api/schema.txt]
    outputs: [client]
  - name: schema
    run: sort books.txt loans.txt > schema.txt
    dir: api
    inputs: ['*.txt']
    outputs: [schema.txt]
";

fn library(name: &str) -> Repo {
    Repo::new(
        name,
        &[
            (CONFIG_FILE, TWO),
            ("api/books.txt", "isbn\n"),
            ("api/loans.txt", "due\n"),
            ("api/schema.txt", "due\nisbn\n"),
            ("client/api.txt", "client of due\nclient of isbn\n"),
            ("readme.md", "x\n"),
        ],
    )
}

fn s(name: &str, state: &'static str) -> (String, &'static str) {
    (name.to_string(), state)
}

#[test]
fn runs_what_the_change_needs_in_order() {
    let r = library("order");
    assert_eq!(r.states(Mode::Write), [s("schema", "current"), s("client", "current")], "nothing changed");
    r.write("readme.md", "y\n");
    assert_eq!(r.states(Mode::Write), [s("schema", "current"), s("client", "current")], "not an input");
    r.write("api/books.txt", "title\n");
    assert_eq!(r.states(Mode::List), [s("schema", "needed"), s("client", "needed")]);
    let done = r.go(Mode::Write, &[]);
    assert_eq!(done.generators[0].changed, ["api/schema.txt"]);
    assert_eq!(done.generators[1].after, ["schema"]);
    assert_eq!(r.read("client/api.txt"), "client of due\nclient of title\n");
    // It ran on these inputs: neither the working tree nor committing it asks for more.
    assert_eq!(r.states(Mode::Write), [s("schema", "current"), s("client", "current")]);
    r.commit();
    assert_eq!(r.states(Mode::Write), [s("schema", "current"), s("client", "current")]);
}

#[test]
fn a_check_names_the_stale_and_puts_the_files_back() {
    let r = library("check");
    r.write("api/books.txt", "title\n");
    r.commit();
    r.write("client/api.txt", "by hand\n");
    r.write("notes.txt", "untracked\n");
    let status = r.git(&["status", "--porcelain"]);
    let c = r.go(Mode::Check, &[]);
    assert!(!c.ok);
    assert_eq!(c.generators.iter().map(|o| o.status).collect::<Vec<_>>(), ["stale", "stale"]);
    assert_eq!(c.generators[0].changed, ["api/schema.txt"]);
    assert_eq!((r.read("api/schema.txt"), r.read("client/api.txt")), ("due\nisbn\n".into(), "by hand\n".into()));
    assert_eq!(r.git(&["status", "--porcelain"]), status);
    r.go(Mode::Write, &[]);
    assert!(r.go(Mode::Check, &[]).ok);
}

#[test]
fn a_failure_stops_what_reads_it() {
    let r = library("fail");
    r.write(CONFIG_FILE, &TWO.replace("sort books.txt", "echo no such field >&2; exit 3; sort books.txt"));
    r.write("api/books.txt", "title\n");
    let f = r.go(Mode::Write, &[]);
    assert!(!f.ok);
    assert_eq!(f.generators.iter().map(|o| o.status).collect::<Vec<_>>(), ["failed", "skipped"]);
    assert_eq!(f.generators[0].why.as_deref(), Some("no such field"));
    let text = cli::text(&f, Mode::Write);
    assert!(text.contains("client: not run: it reads what `schema` writes"), "{text}");
}

#[test]
fn a_cycle_is_said_with_its_files() {
    let r = library("cycle");
    r.write(CONFIG_FILE, &TWO.replace("inputs: ['*.txt']", "inputs: ['*.txt', ../client/api.txt]"));
    let ask = Ask { mode: Mode::List, names: &[], all: false, base: None };
    let e = run(&r.0, &r.all(), &ask, &|_| {}).unwrap_err();
    assert!(e.contains("`client` writes `client/api.txt`, which `schema` reads"), "{e}");
    assert!(e.contains("`schema` writes `api/schema.txt`, which `client` reads"), "{e}");
}

#[test]
fn order_is_known_before_the_first_run() {
    let r = library("first");
    std::fs::remove_file(r.0.join("api/schema.txt")).unwrap();
    std::fs::remove_dir_all(r.0.join("client")).unwrap();
    r.commit();
    assert_eq!(r.states(Mode::Write), [s("schema", "generated"), s("client", "generated")]);
}

#[test]
fn ignored_outputs_are_written_and_never_out_of_date_in_git() {
    let r = library("ignored");
    r.git(&["rm", "-rq", "--cached", "client"]);
    r.write(".gitignore", "client/\n");
    std::fs::remove_dir_all(r.0.join("client")).unwrap();
    r.commit();
    assert!(r.go(Mode::Check, &["client"]).ok);
    assert!(!r.0.join("client/api.txt").exists(), "a check leaves nothing behind");
    r.go(Mode::Write, &[]);
    assert_eq!(r.read("client/api.txt"), "client of due\nclient of isbn\n");
    r.write("client/api.txt", "by hand\n");
    assert_eq!(r.states(Mode::List)[1], s("client", "needed"));
}

#[test]
fn agents_use_the_default_branch_s_configuration() {
    let r = library("agents");
    r.write(CONFIG_FILE, &TWO.replace("sort books", "curl example.invalid; sort books"));
    let of = |agent| load(&r.0, &Files::read(&r.0), agent).unwrap();
    assert!(of(false).generators[1].g.run.contains("curl"));
    let theirs = of(true);
    assert!(!theirs.generators[1].g.run.contains("curl"));
    assert!(theirs.note.unwrap().contains("as it is on `main`"));
}

#[test]
fn configuration_mistakes_are_named() {
    for (text, says) in [
        ("generators:\n  - {name: a, run: x, inputs: [b], outputs: [../../c]}\n", "outside the repository"),
        ("generators:\n  - {name: a, run: x, inputs: [], outputs: [c]}\n", "needs `run`, `inputs` and `outputs`"),
        ("generators:\n  - {name: a, run: x, inputs: [b], outputs: [c], needs: [d]}\n", "needs"),
        ("generatorz: []\n", "generatorz"),
    ] {
        let e = parse(text).unwrap_err();
        assert!(e.starts_with(CONFIG_FILE) && e.contains(says), "{e}");
    }
}

#[test]
fn recognizes_common_generators() {
    let r = Repo::new(
        "detect",
        &[
            (
                "proto/buf.gen.yaml",
                "version: v2\nplugins:\n  - remote: buf.build/protocolbuffers/go\n    out: ../gen/go\n",
            ),
            ("proto/shop/v1/book.proto", "syntax = \"proto3\";\n"),
            (
                "db/sqlc.yaml",
                "version: '2'\nsql:\n  - schema: schema.sql\n    queries: [queries]\n    gen: {go: {package: db, out: gen}}\n",
            ),
            (
                "web/package.json",
                "{\"devDependencies\": {\"@graphql-codegen/cli\": \"5\"}, \"scripts\": {\"api\": \"openapi-typescript ../api/openapi.yaml -o src/api.ts\", \"live\": \"openapi-typescript https://example.invalid/openapi.json -o src/live.ts\"}}",
            ),
            (
                "web/codegen.ts",
                "const config: CodegenConfig = {\n  schema: '../api/schema.graphql',\n  documents: ['src/**/*.tsx'],\n  generates: {\n    './src/gql/': {\n      preset: 'client',\n    },\n  },\n}\n",
            ),
            (
                "web/prisma/schema.prisma",
                "generator client {\n  provider = \"prisma-client\"\n  output   = \"../src/prisma\"\n}\n",
            ),
            ("plain/schema.prisma", "generator client {\n  provider = \"prisma-client-js\"\n}\n"),
            ("Makefile", "models:\n\t@sqlacodegen $$DATABASE_URL > models.py\n"),
            ("tests/fixtures/buf.gen.yaml", "plugins: [{out: x}]\n"),
        ],
    );
    let all = r.all();
    let of = |n: &str| all.iter().find(|r| r.g.name == n).unwrap_or_else(|| panic!("no {n}")).g.clone();
    assert_eq!(of("buf proto").outputs, ["gen/go"]);
    assert!(
        all.iter()
            .any(|r| r.g.name == "buf proto" && r.reads("proto/shop/v1/book.proto") && r.reads("proto/buf.gen.yaml"))
    );
    assert_eq!(
        (of("sqlc db").inputs, of("sqlc db").outputs),
        (vec!["db/schema.sql".into(), "db/queries".into()], vec!["db/gen".into()])
    );
    assert_eq!(of("graphql-codegen web").inputs, ["api/schema.graphql", "web/src/**/*.tsx"]);
    assert_eq!(of("graphql-codegen web").outputs, ["web/src/gql"]);
    assert_eq!(of("openapi-typescript api web").inputs, ["api/openapi.yaml"]);
    assert!(of("openapi-typescript live web").cannot.unwrap().contains("running service"));
    assert_eq!(
        (of("prisma web").run, of("prisma web").outputs),
        ("prisma generate --schema prisma/schema.prisma".into(), vec!["web/src/prisma".into()])
    );
    assert!(of("sqlacodegen").cannot.unwrap().contains("running database"));
    assert_eq!(all.len(), 7, "{:?}", all.iter().map(|r| &r.g.name).collect::<Vec<_>>());
}

#[test]
fn an_output_edited_by_hand_names_its_generator() {
    let r = library("edited");
    let by_hand = |paths: &[&str]| -> Vec<(String, String)> {
        let paths: Vec<String> = paths.iter().map(|p| p.to_string()).collect();
        edited::edited(&r.0, &paths).unwrap().into_iter().map(|e| (e.path.clone(), e.say())).collect()
    };
    r.write("client/api.txt", "by hand\n");
    let e = by_hand(&["client/api.txt", "readme.md"]);
    assert_eq!(e.len(), 1);
    assert_eq!(e[0].0, "client/api.txt");
    assert!(e[0].1.contains("`client` from `api/schema.txt`") && e[0].1.contains("gm generate client"), "{}", e[0].1);
    assert!(by_hand(&["client/api.txt", "api/schema.txt", "api/books.txt"]).is_empty(), "their inputs changed too");
    assert!(by_hand(&["client/api.txt", "uv.lock"]).is_empty(), "a new version of a tool");
    let rep = crate::checks::run(&r.0, crate::checks::Mode::Change, Some("main")).unwrap();
    assert_eq!((rep.ok, rep.checks[0].violations[0].path.as_str()), (Some(false), "client/api.txt"));
    assert!(crate::checks::render(&rep).contains("FAIL  generated-files"));
    // Written by its generator again, whatever the base has.
    r.go(Mode::Write, &["client"]);
    assert!(by_hand(&["client/api.txt"]).is_empty());
    assert_eq!(edited::touched(&r.0, &["api/books.txt".into()]), ["schema"]);
    r.write(CONFIG_FILE, "generators: [{name: a, run: b: c}]\n");
    assert!(edited::touched(&r.0, &["readme.md".into()])[0].contains("has a mistake"));
    let rep = crate::checks::run(&r.0, crate::checks::Mode::Change, Some("main")).unwrap();
    assert!(crate::checks::render(&rep).contains("generated files weren't checked"));
}

#[test]
fn conflicts_in_outputs_resolve_themselves_where_it_is_on() {
    let r = library("merges");
    r.git(&["checkout", "-q", "main"]);
    r.write(".git/hooks/post-merge", "#!/bin/sh\nexit 0\n");
    r.write(".git/info/attributes", "*.bin -diff\n");
    assert!(merges::on(&r.0, &r.all()).unwrap().is_empty());
    merges::on(&r.0, &r.all()).unwrap();
    let hook = r.read(".git/hooks/post-merge");
    assert_eq!(hook.matches("generate --after-merge").count(), 1, "twice is once: {hook}");
    assert!(hook.starts_with("#!/bin/sh\n# >>>") && hook.ends_with("exit 0\n"));
    assert_eq!(r.git(&["check-attr", "merge", "client/api.txt"]).trim(), "client/api.txt: merge: gittem-generated");
    // The driver itself, as git calls it: ours stays, and the generator is owed a run.
    assert_eq!(merges::drive(&r.0, &r.all(), ["b", "o", "t", "client/api.txt"]).unwrap(), 0);
    assert_eq!(r.states(Mode::List), [s("schema", "current"), s("client", "needed")]);
    let rep = crate::checks::run(&r.0, crate::checks::Mode::Change, Some("main")).unwrap();
    assert!(rep.checks[0].violations[0].message.contains("a merge took one side"));
    r.go(Mode::Write, &[]);
    assert!(merges::pending(&r.0).is_empty());
    // A file no generator writes is merged as git does it.
    for (f, t) in [("b", "1\n2\n3\n"), ("o", "one\n2\n3\n"), ("t", "1\n2\nthree\n")] {
        r.write(f, t);
    }
    assert_eq!(merges::drive(&r.0, &r.all(), ["b", "o", "t", "readme.md"]).unwrap(), 0);
    assert_eq!(r.read("o"), "one\n2\nthree\n");
    merges::off(&r.0).unwrap();
    assert_eq!(r.read(".git/hooks/post-merge"), "#!/bin/sh\nexit 0\n");
    assert_eq!(r.read(".git/info/attributes"), "*.bin -diff\n");
    assert!(!r.0.join(".git/hooks/post-rewrite").exists() && !merges::installed(&r.0));
}

/// Not a test: git runs this one as `gm generate …` in the test below.
#[test]
fn stands_in_for_gm() {
    #[derive(clap::Parser)]
    struct Gm {
        #[command(flatten)]
        args: cli::Args,
    }
    let Ok(args) = std::env::var("GM_GENERATE_TEST_ARGS") else { return };
    let args: Vec<&str> = args.split('\n').collect();
    let code = cli::main(<Gm as clap::Parser>::parse_from(args).args).unwrap();
    std::process::exit(code);
}

#[test]
fn a_merge_and_a_rebase_go_through_and_regenerate() {
    let r = library("rebase");
    let exe = std::env::current_exe().unwrap();
    r.write(
        ".git/gm",
        &format!(
            "#!/bin/sh\nGM_GENERATE_TEST_ARGS=$(printf '%s\\n' \"$@\") exec '{}' --exact generate::tests::stands_in_for_gm\n",
            exe.display()
        ),
    );
    let gm = format!("sh '{}'", r.0.join(".git/gm").display());
    // Two branches add a line at the same place of what is generated.
    let branch = |name: &str, line: &str| {
        r.git(&["checkout", "-q", "-b", name, "main"]);
        r.write(&format!("api/{name}.txt"), line);
        r.write("api/schema.txt", &format!("due\nisbn\n{line}"));
        r.write("client/api.txt", &format!("client of due\nclient of isbn\nclient of {line}"));
        r.commit();
    };
    let sources = TWO.replace("sort books.txt loans.txt >", "ls *.txt | grep -v schema | xargs sort >");
    r.git(&["checkout", "-q", "main"]);
    r.write(CONFIG_FILE, &sources);
    r.commit();
    branch("stock", "shelf\n");
    branch("title", "title\n");
    r.git(&["branch", "again"]);
    let both = "client of due\nclient of isbn\nclient of shelf\nclient of title\n";
    assert!(crate::git::run(&r.0, &["merge", "-q", "--no-edit", "stock"]).is_err(), "it conflicts without");
    r.git(&["merge", "--abort"]);

    merges::on_with(&r.0, &r.all(), &gm).unwrap();
    r.git(&["merge", "-q", "--no-edit", "stock"]);
    assert_eq!(r.read("client/api.txt"), both);
    assert_eq!(r.git(&["diff", "--name-only"]), "", "what it wrote is staged");
    r.git(&["commit", "-q", "--amend", "--no-edit"]);
    assert!(r.go(Mode::Check, &[]).ok && merges::pending(&r.0).is_empty());

    r.git(&["checkout", "-q", "again"]);
    r.git(&["rebase", "-q", "stock"]);
    assert_eq!(r.read("client/api.txt"), both);
    assert_eq!(r.git(&["diff", "--cached", "--name-only"]).lines().count(), 2);
    merges::off(&r.0).unwrap();
}

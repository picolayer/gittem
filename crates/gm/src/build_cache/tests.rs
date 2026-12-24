//! Tests of the compile caches: settings, the wrapper scripts, counts and what is detected.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::detect::{Repo, State, others};
use super::stats::{Kept, Raw, parse_ccache, parse_sccache};
use super::*;

struct Tmp(PathBuf);

impl Tmp {
    fn new(tag: &str, files: &[(&str, &str)]) -> Tmp {
        let d = std::env::temp_dir().join(format!("gm-build-cache-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        for (f, text) in files {
            let p = d.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        Tmp(d)
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn no_env(_: &str) -> Option<String> {
    None
}

/// Each cache found in `files`, with its state.
fn states(tag: &str, files: &[(&str, &str)], home: &[(&str, &str)]) -> BTreeMap<String, State> {
    let (repo, home) = (Tmp::new(tag, files), Tmp::new(&format!("{tag}-home"), home));
    let names: Vec<String> = files.iter().map(|(f, _)| f.to_string()).collect();
    let r = Repo { root: &repo.0, files: &names, home: &home.0, env: &no_env };
    others(&r)
        .into_iter()
        .map(|c| {
            assert_eq!(
                c.fix.is_empty(),
                c.state == State::On,
                "{}: says what to do exactly when there is something",
                c.tool
            );
            (c.tool, c.state)
        })
        .collect()
}

#[test]
fn either_side_can_refuse_and_either_can_ask() {
    let user = |b| Settings { sccache: b, ..Default::default() };
    let repo = |b| RepoSettings { sccache: b, ..Default::default() };
    for (u, r, on) in [
        (None, None, false),
        (Some(true), None, true),
        (None, Some(true), true),
        (Some(false), Some(true), false),
        (Some(true), Some(false), false),
    ] {
        assert_eq!(wanted(Tool::Sccache, &user(u), &repo(r)), on, "user {u:?}, repository {r:?}");
        assert!(!wanted(Tool::Ccache, &user(u), &repo(r)));
    }
}

#[test]
fn a_file_with_a_mistake_turns_the_caches_off() {
    let t = Tmp::new("settings", &[("build-cache.yaml", "sccache: true\nsize: 20GB\n")]);
    let (s, e) = load(&t.0);
    assert!(e.unwrap().contains("20GB"));
    assert!(!wanted(Tool::Sccache, &s, &RepoSettings { sccache: Some(true), ccache: None }));
    std::fs::write(t.0.join("build-cache.yaml"), "scache: true\n").unwrap();
    assert!(load(&t.0).1.unwrap().contains("scache"));
    let good = Settings { sccache: Some(true), size: Some("20G".into()), ..Default::default() };
    save(&t.0, &good).unwrap();
    assert_eq!(load(&t.0), (good, None));
    assert_eq!(size_bytes("20G"), 20 << 30);
    assert!(!valid_size("0G") && !valid_size("G") && !valid_size("1.5G") && valid_size("500M"));
}

#[test]
fn a_repository_only_says_yes_or_no() {
    let t = Tmp::new("repo", &[(".gittem/project.yaml", "build_cache:\n  sccache: true\n  dir: /elsewhere\n")]);
    assert_eq!(repo_settings(&t.0), RepoSettings { sccache: Some(true), ccache: None });
}

#[test]
fn a_wrapper_set_elsewhere_is_left_alone() {
    let t =
        Tmp::new("wrapper", &[("shop/Cargo.toml", ""), (".cargo/config.toml", "[build]\nrustc-wrapper = \"mine\"\n")]);
    let ours = t.0.join("cache/sccache");
    let env = |set: &'static [(&'static str, &'static str)]| {
        move |k: &str| set.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string())
    };
    // Cargo reads the config of every folder above, so a repository inside one has it too.
    let at = set_elsewhere(&t.0.join("shop"), Tool::Sccache, &ours, &env(&[])).unwrap();
    assert!(at.ends_with(".cargo/config.toml"), "{at}");
    std::fs::remove_dir_all(t.0.join(".cargo")).unwrap();
    assert_eq!(set_elsewhere(&t.0, Tool::Sccache, &ours, &env(&[])), None);
    let theirs = env(&[("RUSTC_WRAPPER", "mine")]);
    assert_eq!(set_elsewhere(&t.0, Tool::Sccache, &ours, &theirs).unwrap(), "$RUSTC_WRAPPER");
    // A shell where `gm cache env` ran.
    let dir = ours.display().to_string();
    let from_us = move |k: &str| match k {
        "RUSTC_WRAPPER" => Some("sccache".to_string()),
        "SCCACHE_DIR" => Some(dir.clone()),
        _ => None,
    };
    assert_eq!(set_elsewhere(&t.0, Tool::Sccache, &ours, &from_us), None);
}

#[test]
fn worktrees_share_and_incremental_builds_stay() {
    let v = vars(
        Tool::Sccache,
        Path::new("/data/w"),
        Path::new("/data/sccache"),
        "5G",
        &["/src/a".into(), "/src/b".into()],
    );
    assert_eq!((v["RUSTC_WRAPPER"].as_str(), v["SCCACHE_BASEDIRS"].as_str()), ("/data/w", "/src/a:/src/b"));
    assert_eq!(v["SCCACHE_ALLOW_INCREMENTAL"], "1");
    // Turning incremental builds off would make every edit slower.
    assert!(!v.contains_key("CARGO_INCREMENTAL"), "{v:?}");
}

#[cfg(unix)]
#[test]
fn only_downloaded_packages_go_through_the_cache() {
    let t = Tmp::new("wrap", &[("tools/sc cache", "#!/bin/sh\necho cached \"$@\"\n")]);
    let bin = t.0.join("tools/sc cache");
    std::fs::set_permissions(&bin, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let w = wrapper(Tool::Sccache, &bin, &t.0.join("cache")).unwrap();
    assert!(w.ends_with("cache.bin/sccache"));
    let run = |manifest: Option<&str>| {
        let mut c = std::process::Command::new(&w);
        c.args(["echo", "a b"]).env("CARGO_HOME", "/home/kim/.cargo").env_remove("CARGO_MANIFEST_DIR");
        if let Some(m) = manifest {
            c.env("CARGO_MANIFEST_DIR", m);
        }
        String::from_utf8(c.output().unwrap().stdout).unwrap()
    };
    assert_eq!(run(Some("/home/kim/.cargo/registry/src/index.crates.io-1/serde-1.0.0")), "cached echo a b\n");
    assert_eq!(run(Some("/home/kim/.cargo/git/checkouts/x-1/abc")), "cached echo a b\n");
    assert_eq!(run(Some("/src/shop/crates/api")), "a b\n", "the repository's own crate");
    assert_eq!(run(None), "a b\n", "Cargo asking the compiler for its version");
}

#[cfg(unix)]
#[test]
fn debug_objects_and_builds_with_secrets_skip_ccache() {
    let t = Tmp::new("wrapc", &[("ccache", "#!/bin/sh\necho cached \"$@\"\n")]);
    let bin = t.0.join("ccache");
    std::fs::set_permissions(&bin, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let w = wrapper(Tool::Ccache, &bin, &t.0.join("cache")).unwrap();
    let run = |flag: &str, dir: Option<&str>| {
        let mut c = std::process::Command::new(&w);
        c.args(["echo", flag, "a b.c"]).env_remove("CCACHE_DIR");
        if let Some(d) = dir {
            c.env("CCACHE_DIR", d);
        }
        String::from_utf8(c.output().unwrap().stdout).unwrap()
    };
    assert_eq!(run("-O2", Some("/cache")), "cached echo -O2 a b.c\n");
    assert_eq!(run("-g0", Some("/cache")), "cached echo -g0 a b.c\n");
    assert_eq!(run("-g", Some("/cache")), "-g a b.c\n");
    assert_eq!(run("-ggdb3", Some("/cache")), "-ggdb3 a b.c\n");
    assert_eq!(run("-O2", None), "-O2 a b.c\n", "CMake remembers the launcher where the variables aren't set");
}

/// `gm cache env` ran in this shell, then the folder in the settings changed.
#[cfg(unix)]
#[test]
fn a_shells_old_cache_is_still_recognized() {
    let t = Tmp::new("old", &[("own/sccache", "#!/bin/sh\nexec \"$@\"\n")]);
    let (old, now) = (t.0.join("old"), t.0.join("now"));
    for tool in TOOLS {
        let w = wrapper(tool, Path::new("/usr/bin/true"), &old).unwrap();
        let set = vars(tool, &w, &old, SIZE, &[]);
        assert!(from_us(tool, &old, &|k| set.get(k).cloned()));
        assert!(from_us(tool, &now, &|k| set.get(k).cloned()), "{}", tool.name());
    }
    let theirs = t.0.join("own/sccache").display().to_string();
    assert!(!from_us(Tool::Sccache, &now, &|k| (k == "RUSTC_WRAPPER").then(|| theirs.clone())));
    assert!(!from_us(Tool::Sccache, &now, &no_env));
}

#[test]
fn checkouts_are_remembered_while_they_exist() {
    let t = Tmp::new("roots", &[("a/x", ""), ("b/x", "")]);
    let (dir, a, b) = (t.0.join("sccache"), t.0.join("a"), t.0.join("b"));
    assert_eq!(roots(&dir, &a), std::slice::from_ref(&a));
    assert_eq!(roots(&dir, &b), [a.clone(), b.clone()]);
    std::fs::remove_dir_all(&a).unwrap();
    assert_eq!(roots(&dir, &b), [b]);
}

#[test]
fn counts_go_on_when_the_server_restarts() {
    let raw = |hits, misses, compile_ms, read_ms| Raw { hits, misses, compile_ms, read_ms };
    let mut k = Kept::default();
    k.add(1, raw(0, 10, 10_000, 0));
    k.add(1, raw(5, 10, 10_000, 100));
    assert_eq!((k.counts().hits, k.counts().misses, k.counts().saved_ms), (5, 10, Some(4_900)));
    // Another server starts from zero, even when it has counted more by the time it's read.
    k.add(2, raw(20, 10, 10_000, 200));
    assert_eq!((k.counts().hits, k.counts().misses), (25, 20));
    // The same one, its counters set back to zero.
    k.add(2, raw(1, 0, 0, 10));
    assert_eq!((k.counts().hits, k.counts().misses), (26, 20));
}

#[test]
fn both_tools_statistics_are_read() {
    let (raw, roots) = parse_sccache(
        r#"{"stats":{"cache_hits":{"counts":{"Rust":31,"C/C++":4}},"cache_misses":{"counts":{"Rust":3}},
            "compiler_write_duration":{"secs":4,"nanos":470000000},"cache_read_hit_duration":{"secs":0,"nanos":30000000}},
            "basedirs":["/src/shop/"]}"#,
    )
    .unwrap();
    assert_eq!(raw, Raw { hits: 35, misses: 3, compile_ms: 4470, read_ms: 30 });
    assert_eq!(roots, [PathBuf::from("/src/shop")]);
    assert!(parse_sccache("couldn't connect").is_none());
    let (c, bytes) =
        parse_ccache("cache_miss\t2\ncache_size_kibibyte\t10\ndirect_cache_hit\t3\npreprocessed_cache_hit\t1\n");
    assert_eq!((c.hits, c.misses, bytes), (4, 2, 10240));
}

#[test]
fn caches_tools_share_by_themselves_need_nothing() {
    let s = states(
        "shared",
        &[
            ("go.mod", ""),
            ("web/pnpm-lock.yaml", ""),
            ("uv.lock", ""),
            ("Shop.csproj", ""),
            ("turbo.json", "{}"),
            ("nx.json", "{}"),
        ],
        &[],
    );
    assert_eq!(s.len(), 6, "{s:?}");
    assert!(s.values().all(|s| *s == State::On), "{s:?}");
}

#[test]
fn caches_that_are_off_or_per_worktree_say_how_to_share_them() {
    let s = states(
        "off",
        &[
            ("settings.gradle.kts", ""),
            ("gradle.properties", "org.gradle.caching = false\n"),
            ("pom.xml", ""),
            ("MODULE.bazel", ""),
            (".bazelrc", "# build --disk_cache=/x\nbuild -c opt\n"),
            ("turbo.json", "{\n  \"cacheDir\": \".turbo/cache\"\n}"),
            ("nx.json", "{\n  \"cacheDirectory\": \"tmp/nx\"\n}"),
            ("pnpm-lock.yaml", ""),
            ("pnpm-workspace.yaml", "storeDir: ./.store\n"),
            ("uv.lock", ""),
            ("uv.toml", "no-cache = true\n"),
            ("yarn.lock", ""),
            ("package.json", "{\"packageManager\": \"yarn@3.6.0\"}"),
        ],
        &[],
    );
    use State::*;
    let want = [
        ("bazel", PerWorktree),
        ("gradle", Off),
        ("maven", Off),
        ("nx", PerWorktree),
        ("pnpm", PerWorktree),
        ("turborepo", PerWorktree),
        ("uv", Off),
        ("yarn", PerWorktree),
    ];
    assert_eq!(s.iter().map(|(k, v)| (k.as_str(), *v)).collect::<Vec<_>>(), want);
}

#[test]
fn the_persons_own_config_counts() {
    let s = states(
        "home",
        &[("gradlew", ""), ("gradle.properties", "org.gradle.caching=false\n"), ("WORKSPACE", "")],
        &[(".gradle/gradle.properties", "org.gradle.caching=true\n"), (".bazelrc", "common --disk_cache\n")],
    );
    assert!(s.values().all(|s| *s == State::On), "{s:?}");
}

#[test]
fn lockfiles_in_test_data_dont_count() {
    let s = states("fixtures", &[("tests/fixtures/app/go.mod", ""), ("vendor/x/pom.xml", "")], &[]);
    assert!(s.is_empty(), "{s:?}");
}

#[test]
fn a_nested_manifest_counts_as_in_the_report() {
    let t = Tmp::new("nested", &[("README.md", ""), ("tests/fixtures/app/Cargo.toml", "")]);
    let git = |args: &[&str]| {
        let ok = std::process::Command::new("git").args(args).current_dir(&t.0).output().unwrap().status.success();
        assert!(ok, "{args:?}");
    };
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    let both = || {
        let files = crate::worktree::steps::tracked(&t.0);
        let said = TOOLS.map(|tool| uses(&t.0, &files, tool));
        assert_eq!(TOOLS.map(|tool| has(&t.0, tool)), said);
        said
    };
    assert_eq!(both(), [false, false], "test data isn't the repository's code");
    // Added after the first answer: looked for again.
    for (file, want) in
        [("apps/desktop/src-tauri/Cargo.toml", [true, false]), ("native/audio/codec/CMakeLists.txt", [true, true])]
    {
        std::fs::create_dir_all(t.0.join(file).parent().unwrap()).unwrap();
        std::fs::write(t.0.join(file), "").unwrap();
        git(&["add", "-A"]);
        assert_eq!(both(), want, "{file}");
    }
}

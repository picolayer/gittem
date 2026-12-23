//! Tests for resources on demand: what commands need, the catalog, and the manager's leases,
//! starts and stops, with a resource made of shell commands on a temp folder.

use std::path::{Path, PathBuf};
use std::time::Duration;

use super::*;

fn need_names(cmd: &str, cfg: &Config) -> Vec<(String, bool)> {
    needs(cmd, cfg).into_iter().map(|n| (n.name, n.wait)).collect()
}

#[test]
fn reads_what_commands_need() {
    let cfg = Config::default();
    let docker = vec![("docker".to_string(), true)];
    for c in [
        "docker compose up -d",
        "sudo docker ps",
        "cd services && docker build -t x .",
        "timeout 60 docker run --rm alpine true",
        "FOO=1 docker-compose up",
        "kind create cluster --name t",
        "bash -c 'docker ps -a'",
        "make up; docker logs api | tail",
        "until docker exec db healthcheck.sh; do sleep 1; done",
        "if ! docker info >/dev/null 2>&1; then exit 1; fi",
        "while true; do docker ps; sleep 5; done",
    ] {
        assert_eq!(need_names(c, &cfg), docker, "{c}");
    }
    for c in [
        "docker --version",
        "docker -v",
        "docker help",
        "docker context ls",
        "echo docker",
        "grep docker README.md",
        "ls",
    ] {
        assert!(need_names(c, &cfg).is_empty(), "{c}");
    }
    // It waits itself.
    assert_eq!(need_names("gm resources need docker", &cfg), vec![("docker".to_string(), false)]);
    assert_eq!(need_names("podman ps", &cfg), vec![("podman".to_string(), true)]);
    // The config adds programs.
    let cfg: Config =
        serde_yaml_ng::from_str("resources:\n  db:\n    start: a\n    stop: b\n    ready: c\n    commands: [psql]\n")
            .unwrap();
    assert_eq!(need_names("psql -h localhost -c 'select 1'", &cfg), vec![("db".to_string(), true)]);
}

#[test]
fn reads_creation_times() {
    assert_eq!(created_ms("2026-12-20 10:15:03 +0100 CET"), Some(1_797_758_103_000));
    assert_eq!(created_ms("2026-12-20 10:15:03.123456 +0100 CET"), Some(1_797_758_103_000));
    assert_eq!(created_ms("2026-12-20T09:15:03.5Z"), Some(1_797_758_103_000));
    assert_eq!(created_ms("2026-12-20T04:15:03-05:00"), Some(1_797_758_103_000));
    assert_eq!(created_ms("1999-02-28 23:00:00 +0000 UTC"), Some(920_242_800_000));
    assert_eq!(created_ms("1797758103"), Some(1_797_758_103_000));
    assert_eq!(created_ms("an hour ago"), None);
}

#[test]
fn tells_engines_by_their_sockets() {
    let id = |p: &str| catalog::engine_at(p).map(|e| e.id);
    assert_eq!(id("/Users/a/.orbstack/run/docker.sock"), Some("orbstack"));
    assert_eq!(id("/Users/a/.docker/run/docker.sock"), Some("docker-desktop"));
    assert_eq!(id("/Users/a/.colima/default/docker.sock"), Some("colima"));
    assert_eq!(id("/Users/a/.rd/docker.sock"), Some("rancher-desktop"));
    assert_eq!(id("/var/run/docker.sock"), None);
}

#[test]
fn the_config_adds_and_changes_resources() {
    let cfg: Config = serde_yaml_ng::from_str(
        "idle_minutes: 5\nresources:\n  db:\n    title: Local Postgres\n    start: brew services start postgresql\n    \
         stop: brew services stop postgresql\n    ready: pg_isready\n    idle_minutes: 30\n  half:\n    start: x\n",
    )
    .unwrap();
    let defs = defs(&cfg);
    let db = defs.iter().find(|d| d.name == "db").unwrap();
    assert_eq!(db.title, "Local Postgres");
    assert_eq!(db.idle_ms, 30 * 60_000);
    assert_eq!(db.manage, Manage::Auto);
    // Without stop and ready it isn't a resource.
    assert!(!defs.iter().any(|d| d.name == "half"));
    assert!(serde_yaml_ng::from_str::<Config>("resources:\n  db:\n    stat: x\n").is_err());
}

fn temp() -> PathBuf {
    let d = std::env::temp_dir().join(format!("gm-res-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A resource that runs while `up` exists in `dir`, holding what `items` lists.
fn fake(dir: &Path, idle_ms: u64, manage: Manage, start: &str) -> Def {
    let d = dir.display();
    Def {
        name: "fake".into(),
        title: "Fake engine".into(),
        start: start.replace("{dir}", &d.to_string()),
        stop: format!("rm -f {d}/up"),
        ready: format!("test -f {d}/up"),
        list: Some(format!("cat {d}/items 2>/dev/null || true")),
        commands: vec!["fakectl".into()],
        idle_ms,
        manage,
        start_timeout_ms: 30_000,
    }
}

fn agent(session: &str) -> Who {
    Who { owner: session.into(), agent: Some("Claude Code".into()), project: Some("demo".into()), cwd: None }
}

fn secs_now() -> u64 {
    crate::sysdetect::now_ms() / 1000
}

#[test]
fn starts_what_a_session_needs_and_stops_it_when_idle() {
    let dir = temp();
    let m = Manager::with_defs(dir.clone(), vec![fake(&dir, 0, Manage::Auto, "touch {dir}/up")]);
    let r = m.need("fake", &agent("s-1"), Duration::from_secs(5), true);
    assert!(r.ready && r.started, "{r:?}");
    assert!(r.text.starts_with("Fake engine wasn't running, so gittem started it"), "{}", r.text);
    let v = &m.view(false)[0];
    assert!(v.started_by_gittem.is_some());
    assert_eq!(v.leases.len(), 1);

    // Asked again while it runs: nothing to say.
    let r = m.need("fake", &agent("s-1"), Duration::from_secs(5), true);
    assert!(r.ready && !r.started && r.text.is_empty(), "{r:?}");

    // The lease ends (idle 0), and gittem stops what it started.
    assert!(m.tick());
    assert!(!dir.join("up").exists());
    let v = &m.view(false)[0];
    assert!(v.started_by_gittem.is_none() && v.leases.is_empty());
    assert!(v.log[0].what.starts_with("stopped: no session has used it"), "{:?}", v.log);

    // The session comes back: it's started again, and the session is told.
    let (notes, again) = m.touch("s-1", true);
    assert_eq!(again, ["fake"]);
    assert!(notes[0].contains("was stopped while this session was idle"), "{notes:?}");
    // Only once.
    assert!(m.touch("s-1", true).1.is_empty());
    // A person isn't a session.
    assert!(m.touch("cli", true).1.is_empty());
}

#[test]
fn says_who_stopped_it() {
    let dir = temp();
    let m = Manager::with_defs(dir.clone(), vec![fake(&dir, 60_000, Manage::Auto, "touch {dir}/up")]);
    let who = |agent: Option<&str>| Who { owner: "cli".into(), agent: agent.map(String::from), ..Default::default() };
    for (agent, want) in [(None, "stopped: stopped by you (CLI)"), (Some("Codex"), "stopped: stopped by Codex")] {
        assert!(m.start_now("fake", &who(agent)).started);
        m.stop_now("fake", &who(agent)).unwrap();
        assert_eq!(m.view(false)[0].log[0].what, want);
    }
}

#[test]
fn never_stops_what_a_person_started() {
    let dir = temp();
    std::fs::write(dir.join("up"), "").unwrap();
    let m = Manager::with_defs(dir.clone(), vec![fake(&dir, 0, Manage::Auto, "touch {dir}/up")]);
    let r = m.need("fake", &agent("s-1"), Duration::from_secs(5), true);
    assert!(r.ready && !r.started, "{r:?}");
    m.tick();
    m.tick();
    assert!(dir.join("up").exists());
    assert!(m.view(false)[0].started_by_gittem.is_none());

    // Unless it's handed over.
    let m = Manager::with_defs(dir.clone(), vec![fake(&dir, 0, Manage::Always, "touch {dir}/up")]);
    m.tick();
    assert!(!dir.join("up").exists());

    // And `never` doesn't start it.
    let m = Manager::with_defs(dir.clone(), vec![fake(&dir, 0, Manage::Never, "touch {dir}/up")]);
    let r = m.need("fake", &agent("s-1"), Duration::from_secs(1), true);
    assert!(!r.ready && !r.starting && r.text.contains("manage = \"never\""), "{r:?}");
    assert!(!dir.join("up").exists());
}

#[test]
fn keeps_running_what_holds_things_agents_did_not_start() {
    let dir = temp();
    let m = Manager::with_defs(dir.clone(), vec![fake(&dir, 0, Manage::Auto, "touch {dir}/up")]);
    assert!(m.need("fake", &agent("s-1"), Duration::from_secs(5), true).ready);
    // The session's command started one thing; something older runs too.
    std::fs::write(dir.join("items"), format!("mine {}\nold {}\n", secs_now(), secs_now() - 3600)).unwrap();
    m.ran("fake", "s-1");
    m.tick();
    assert!(dir.join("up").exists());
    assert_eq!(m.view(false)[0].kept, ["old"]);
    assert!(m.view(false)[0].log[0].what.starts_with("kept running: 1 thing runs"));

    // Once only the agents' things run, it stops.
    std::fs::write(dir.join("items"), format!("mine {}\n", secs_now())).unwrap();
    m.tick();
    assert!(!dir.join("up").exists());
}

#[test]
fn keeps_running_while_it_cannot_tell_what_is_in_it() {
    let dir = temp();
    let def = Def {
        list: Some(format!("test ! -f {}/broken", dir.display())),
        // A name of its own: other tests' engines look for builds too.
        commands: vec!["fakebuildctl".into()],
        ..fake(&dir, 0, Manage::Auto, "touch {dir}/up")
    };
    let m = Manager::with_defs(dir.clone(), vec![def]);
    assert!(m.need("fake", &agent("s-1"), Duration::from_secs(5), true).started);
    std::fs::write(dir.join("broken"), "").unwrap();
    m.tick();
    m.tick();
    assert!(dir.join("up").exists());
    let log = m.view(false)[0].log.iter().filter(|l| l.what.contains("couldn't list")).count();
    assert_eq!(log, 1, "said once");
    std::fs::remove_file(dir.join("broken")).unwrap();

    // An image being built isn't in the list.
    std::fs::write(dir.join("fakebuildctl"), "read line\n").unwrap();
    let mut build = std::process::Command::new("sh")
        .arg(dir.join("fakebuildctl"))
        .args(["build", "."])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    m.tick();
    assert!(dir.join("up").exists());
    build.kill().unwrap();
    build.wait().unwrap();
    m.tick();
    assert!(!dir.join("up").exists(), "{:?}", m.view(false)[0].log);
}

#[test]
fn a_slow_start_is_waited_for_by_the_next_request() {
    let dir = temp();
    let m = Manager::with_defs(dir.clone(), vec![fake(&dir, 60_000, Manage::Auto, "sleep 1; touch {dir}/up")]);
    let r = m.need("fake", &agent("s-1"), Duration::ZERO, true);
    assert!(!r.ready && r.starting, "{r:?}");
    assert!(r.text.contains("Run `gm resources need fake`"), "{}", r.text);
    // The second request doesn't start it again; it waits for the first start.
    let r = m.need("fake", &agent("s-2"), Duration::from_secs(10), true);
    assert!(r.ready, "{r:?}");
    let v = &m.view(false)[0];
    assert_eq!(v.leases.len(), 2);
    assert_eq!(v.log.iter().filter(|l| l.what.starts_with("starting it for")).count(), 1);
    // Leases are held: it stays up.
    m.tick();
    assert!(dir.join("up").exists());
}

#[test]
fn a_session_that_asks_once_it_runs_is_told_nothing() {
    let dir = temp();
    let m = Manager::with_defs(dir.clone(), vec![fake(&dir, 60_000, Manage::Auto, "sleep 0.3; touch {dir}/up")]);
    assert!(m.need("fake", &agent("s-1"), Duration::ZERO, true).starting);
    std::thread::sleep(Duration::from_millis(1_500));
    // The start has finished, and this request is the first to see it: it wasn't waiting for it.
    let r = m.need("fake", &agent("s-2"), Duration::from_secs(3), true);
    assert!(r.ready && !r.started && r.text.is_empty(), "{r:?}");
    // The start is still recorded as gittem's.
    let v = &m.view(false)[0];
    assert!(v.started_by_gittem.is_some());
    assert!(v.log.iter().any(|l| l.what.starts_with("ready after")), "{:?}", v.log);
}

#[test]
fn unknown_resources_are_said_so() {
    let dir = temp();
    let m = Manager::with_defs(dir, vec![]);
    let r = m.need("docker", &agent("s-1"), Duration::ZERO, true);
    assert!(!r.known && !r.ready);
}

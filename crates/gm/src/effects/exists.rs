//! Whether what an entry names is still there, asked of the machine: a container can end on its
//! own, and a worktree, a branch or a database be removed by someone else. Only a clear no counts.
//! An engine that is off, or an answer that takes too long, leaves the entry open, and known not
//! to be checked.

use std::collections::HashMap;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::{Entry, database};

/// For all the questions of one call together.
const LIMIT: Duration = Duration::from_millis(1500);

/// What the machine said.
#[derive(Default)]
pub(super) struct Answers {
    /// The ids of the entries whose thing is gone.
    pub gone: Vec<String>,
    /// And of those it said nothing about.
    pub unsure: Vec<String>,
}

pub(super) fn ask(entries: &[Entry]) -> Answers {
    let mut asked = Asked { until: Instant::now() + LIMIT, lists: HashMap::new() };
    let mut out = Answers::default();
    for e in entries {
        match is_there(e, &mut asked) {
            Some(false) => out.gone.push(e.id.clone()),
            None => out.unsure.push(e.id.clone()),
            Some(true) => {}
        }
    }
    out
}

/// Whether [`ask`] can say anything about this kind.
pub(super) fn can_tell(kind: &str) -> bool {
    matches!(kind, "worktree" | "container" | "image" | "branch" | "database")
}

struct Asked {
    until: Instant,
    /// What each listing command printed; None when it failed.
    lists: HashMap<String, Option<String>>,
}

impl Asked {
    fn list(&mut self, dir: Option<&Path>, words: &[&str]) -> Option<&str> {
        let key = format!("{dir:?} {}", words.join(" "));
        let until = self.until;
        self.lists.entry(key).or_insert_with(|| output(dir, words, until)).as_deref()
    }
}

/// None when that can't be asked, or the answer isn't clear.
fn is_there(e: &Entry, asked: &mut Asked) -> Option<bool> {
    let text = e.effect.undo.as_deref()?;
    let undo = crate::text::shell_commands(text).into_iter().next()?;
    let words: Vec<&str> = undo.words.iter().map(String::as_str).collect();
    let cwd = Path::new(e.folder()?);
    if let ("worktree", Some(path)) = (e.effect.kind.as_str(), words.last()) {
        // With its parent folder: without it, this may be another machine's path.
        let path = cwd.join(path);
        let here = cwd.exists() || path.parent().is_some_and(Path::exists);
        return if path.exists() { Some(true) } else { here.then_some(false) };
    }
    // An agent on another machine has other containers.
    if !cwd.exists() {
        return None;
    }
    if e.effect.kind == "database" {
        let q = database::question(text)?;
        let words: Vec<&str> = q.words.iter().map(String::as_str).collect();
        // Compose finds its project by the folder.
        let there = database::lists(asked.list(Some(cwd), &words)?, &q.name);
        return (there || q.named).then_some(there);
    }
    match words.as_slice() {
        [prog @ ("docker" | "podman"), "rm", "-f", name] => asked
            .list(None, &[prog, "ps", "-a", "--no-trunc", "--format", "{{.ID}} {{.Names}}"])
            .map(|l| lists_container(l, name)),
        [prog @ ("docker" | "podman"), kind @ ("volume" | "network"), "rm", name] => {
            asked.list(None, &[prog, kind, "ls", "--format", "{{.Name}}"]).map(|l| l.lines().any(|x| x.trim() == *name))
        }
        // Podman lists images under their registry's name.
        ["docker", "rmi", name] if !name.contains('@') => asked
            .list(None, &["docker", "images", "--format", "{{.Repository}}:{{.Tag}}"])
            .map(|l| lists_image(l, name)),
        ["git", "push", remote, "--delete", name] => {
            // Only where a fetch keeps a copy of every branch does a missing copy say anything.
            let all = asked
                .list(Some(cwd), &["git", "config", "--get-all", &format!("remote.{remote}.fetch")])?
                .contains("refs/heads/*:");
            let refs = asked
                .list(Some(cwd), &["git", "for-each-ref", "--format=%(refname)", &format!("refs/remotes/{remote}")])
                .filter(|l| all && !l.is_empty())?;
            let full = format!("refs/remotes/{remote}/{name}");
            Some(refs.lines().any(|x| x == full))
        }
        _ => None,
    }
}

/// `docker ps` lines of an id and its names, and a container's name or the start of its id.
fn lists_container(list: &str, name: &str) -> bool {
    list.lines()
        .filter_map(|l| l.split_once(' '))
        .any(|(id, names)| names.trim().split(',').any(|n| n == name) || (name.len() >= 12 && id.starts_with(name)))
}

fn lists_image(list: &str, name: &str) -> bool {
    let name = name.trim_start_matches("docker.io/").trim_start_matches("library/");
    let tagged = name.rsplit('/').next().is_some_and(|last| last.contains(':'));
    let full = if tagged { name.to_string() } else { format!("{name}:latest") };
    list.lines().any(|l| l.trim() == full)
}

/// What a command prints, when it succeeds before `until`.
fn output(dir: Option<&Path>, words: &[&str], until: Instant) -> Option<String> {
    let mut c = Command::new(words[0]);
    c.args(&words[1..]).env("PATH", crate::resources::path_env());
    // The agent's shell may have others: only what its command said counts.
    for v in ["PGHOST", "PGHOSTADDR", "PGPORT", "PGSERVICE"] {
        c.env_remove(v);
    }
    c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    if let Some(d) = dir {
        c.current_dir(d);
    }
    let mut child = c.spawn().ok()?;
    let mut pipe = child.stdout.take()?;
    // Read while it runs: a long list would fill the pipe and never end.
    let read = std::thread::spawn(move || {
        let mut s = String::new();
        pipe.read_to_string(&mut s).map(|_| s)
    });
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return read.join().ok()?.ok().filter(|_| status.success()),
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_a_container_and_an_image_in_a_list() {
        let id = "4f".repeat(32);
        let ps = format!("{id} lunch-db,web/db\n");
        assert!(lists_container(&ps, "lunch-db") && lists_container(&ps, &id[..12]));
        assert!(!lists_container(&ps, "lunch") && !lists_container(&ps, "4f4f"));
        assert!(!lists_container("", "lunch-db"));
        let images = "redis:latest\nghcr.io/acme/tool:2\n";
        assert!(lists_image(images, "redis") && lists_image(images, "docker.io/library/redis:latest"));
        assert!(lists_image(images, "ghcr.io/acme/tool:2") && !lists_image(images, "redis:7"));
    }

    #[test]
    fn a_failed_or_slow_command_says_nothing() {
        let soon = || Instant::now() + Duration::from_millis(300);
        assert_eq!(output(None, &["echo", "hi"], soon() + LIMIT).as_deref(), Some("hi\n"));
        assert_eq!(output(None, &["false"], soon()), None);
        assert_eq!(output(None, &["sleep", "20"], soon()), None);
        assert_eq!(output(None, &["gm-no-such-program"], soon()), None);
    }
}

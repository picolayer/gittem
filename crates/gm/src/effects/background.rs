//! Which process a command sent to the background is. Several checkouts run the same command
//! line at once (every worktree its dev server), so an undo names the process, never a pattern
//! that would stop all of them.

use std::path::Path;

use sysinfo::{Pid, Process, ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, System, UpdateKind};

use super::Effect;

/// A hook runs right after its command, and agents' shells end one after ten minutes: a process
/// older than this was there before it.
const RECENT_S: u64 = 11 * 60;

/// Give each background effect the process it is, run by a command in `cwd`. One whose process
/// has already ended left nothing and is dropped; one that can't be told from others of the same
/// command line has no undo and says so.
pub fn locate(effects: Vec<Effect>, command: &str, cwd: &Path) -> Vec<Effect> {
    if effects.iter().all(|e| e.kind != "background") {
        return effects;
    }
    let Some(sys) = processes(ProcessesToUpdate::All) else { return effects };
    let now = crate::sysdetect::now_ms() / 1000;
    let cwd = cwd.canonicalize().unwrap_or_else(|_| cwd.to_path_buf());
    // `cd web && npm run dev &` runs in a folder of it.
    let moved = crate::text::shell_commands(command)
        .iter()
        .any(|c| c.words.first().is_some_and(|w| matches!(w.as_str(), "cd" | "pushd")));
    let of = |mut e: Effect| {
        if e.kind != "background" {
            return Some(e);
        }
        let same: Vec<&Process> = sys.processes().values().filter(|p| alive(p) && runs(&words(p), &e.argv)).collect();
        if same.is_empty() {
            return None;
        }
        let ours: Vec<&&Process> = same
            .iter()
            .filter(|p| now.saturating_sub(p.start_time()) <= RECENT_S)
            .filter(|p| p.cwd().is_some_and(|d| d == cwd || (moved && d.starts_with(&cwd))))
            .collect();
        // A launcher and what it launched can share a command line: the launcher.
        let mut roots = ours.iter().filter(|p| !ours.iter().any(|q| p.parent() == Some(q.pid())));
        match (roots.next(), roots.next()) {
            (Some(p), None) => {
                e.undo = Some(format!("kill {}", p.pid()));
                (e.pid, e.started) = (Some(p.pid().as_u32()), Some(p.start_time()));
            }
            _ => e.what.push_str(", one of several processes with that command line: find this one before stopping it"),
        }
        Some(e)
    };
    effects.into_iter().filter_map(of).collect()
}

/// Whether the process of a background effect has ended (its number may be another's by now).
/// Says nothing of one whose process isn't known.
pub fn exited(e: &Effect) -> bool {
    let Some(pid) = e.pid.map(Pid::from_u32) else { return false };
    let Some(sys) = processes(ProcessesToUpdate::Some(&[pid])) else { return false };
    sys.process(pid).is_none_or(|p| !alive(p) || e.started.is_some_and(|s| s != p.start_time()))
}

fn processes(which: ProcessesToUpdate<'_>) -> Option<System> {
    let mut sys = System::new().ok()?;
    let read = ProcessRefreshKind::nothing().with_cmd(UpdateKind::Always).with_cwd(UpdateKind::Always).without_tasks();
    sys.refresh_processes_specifics(which, true, read);
    Some(sys)
}

fn alive(p: &Process) -> bool {
    !matches!(p.status(), ProcessStatus::Zombie | ProcessStatus::Dead)
}

fn words(p: &Process) -> Vec<String> {
    split(p.cmd().iter().map(|w| w.to_string_lossy()))
}

/// Words as `ps` shows them: quoting is gone, so an argument with spaces is several.
fn split<S: AsRef<str>>(args: impl Iterator<Item = S>) -> Vec<String> {
    args.flat_map(|a| a.as_ref().split_whitespace().map(String::from).collect::<Vec<_>>()).collect()
}

/// Whether a process with the command line `have` is `argv` running: itself, by another name of
/// its program (`python3` is `…/Python`), or as a script its interpreter runs (`node …/vite`).
fn runs(have: &[String], argv: &[String]) -> bool {
    let want = split(argv.iter());
    let base = |w: &str| w.rsplit('/').next().unwrap_or(w).to_lowercase();
    let (Some((prog, args)), Some(first)) = (want.split_first(), have.first()) else { return false };
    // A shell given the whole line (`zsh -c '… npm run dev &'`) isn't what it started.
    let shell = matches!(base(first).trim_start_matches('-'), "sh" | "bash" | "zsh" | "dash" | "fish");
    if shell && base(prog) != base(first) && have.get(1).is_some_and(|w| w.starts_with('-')) {
        return false;
    }
    let at = have.iter().take(3).position(|w| base(w) == base(prog));
    match at {
        Some(i) => have[i + 1..] == *args,
        None => !args.is_empty() && have[1..] == *args,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_a_command_line_as_ps_shows_it() {
        let v = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
        assert!(runs(&v("npm run dev"), &v("npm run dev")));
        assert!(runs(&v("node /w/node_modules/.bin/vite --port 3000"), &v("vite --port 3000")));
        assert!(runs(&v("/opt/Python.app/Python -m http.server 8000"), &v("python3 -m http.server 8000")));
        assert!(runs(&v("sh dev.sh"), &v("sh dev.sh")));
        assert!(runs(&v("python3 -c serve( 8000 )"), &["python3".into(), "-c".into(), "serve( 8000 )".into()]));
        assert!(!runs(&v("npm run dev:docs"), &v("npm run dev")));
        assert!(!runs(&v("npm run dev --host"), &v("npm run dev")));
        assert!(!runs(&v("/bin/zsh -c npm run dev"), &v("npm run dev")));
        assert!(!runs(&v("vim vite"), &v("node")));
    }

    #[test]
    fn a_background_process_is_named_by_its_pid_and_folder() {
        let base = std::env::temp_dir().join(format!("gm-bg-{}", uuid::Uuid::new_v4().simple()));
        let (mine, theirs) = (base.join("mine"), base.join("theirs"));
        std::fs::create_dir_all(&mine).unwrap();
        std::fs::create_dir_all(&theirs).unwrap();
        // Made here, so no other command line holds it.
        let secs = format!("3{}.25", uuid::Uuid::new_v4().as_u128() % 1_000_000);
        let start = |d: &Path| std::process::Command::new("sleep").arg(&secs).current_dir(d).spawn().unwrap();
        let effects = || {
            vec![Effect {
                argv: vec!["sleep".into(), secs.clone()],
                ..super::super::effect("background", "x".into(), None)
            }]
        };
        assert!(locate(effects(), "sleep &", &mine).is_empty(), "nothing runs: nothing was left");

        let mut other = start(&theirs);
        let unsure = locate(effects(), "sleep &", &mine);
        assert!(unsure[0].undo.is_none() && unsure[0].what.contains("one of several"), "{unsure:?}");
        let mut own = start(&mine);
        let found = locate(effects(), "sleep &", &mine);
        assert_eq!(found[0].undo, Some(format!("kill {}", own.id())), "not the other folder's");
        assert!(!exited(&found[0]));
        // The same number, started at another time, is another process.
        assert!(exited(&Effect { started: Some(1), ..found[0].clone() }));
        own.kill().unwrap();
        own.wait().unwrap();
        assert!(exited(&found[0]) && !exited(&unsure[0]));
        other.kill().unwrap();
        other.wait().unwrap();
        std::fs::remove_dir_all(&base).unwrap();
    }
}

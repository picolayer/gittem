//! `gm run --env-file`: the command's variables in a file, for programs that read only files. The
//! file is outside the repository, only its owner can read it, and it goes when the run ends.
//!
//! The file is removed by a small process of its own that waits for gm to go away, however that
//! happens: a signal or a crash of gm leaves nobody else to do it. After a power cut, the next run
//! removes what is left. A named pipe would never touch the disk, but programs that read their env
//! file twice, or watch it, hang or get half of it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use anyhow::{Context, Result, bail};

use super::store::Item;

/// Waits for the end of its input, which only gm holds, then removes the folder and the link.
const GUARD: &str = r#"trap '' INT TERM HUP
read -r _
[ -n "$2" ] && [ "$(readlink "$2")" = "$1/env" ] && rm -f "$2"
rm -rf "$1""#;

pub(super) struct EnvFile {
    dir: PathBuf,
    guard: Option<Child>,
}

impl EnvFile {
    /// The variables in a file, and a link to it at `link` for programs that look for a file there.
    pub fn new(items: &BTreeMap<String, Item>, link: Option<&Path>) -> Result<EnvFile> {
        // Inside the secrets folder, which the agents' settings keep closed (harness.rs).
        Self::within(&crate::sysdetect::gittem_dir().join("secrets").join("run"), items, link)
    }

    fn within(base: &Path, items: &BTreeMap<String, Item>, link: Option<&Path>) -> Result<EnvFile> {
        if !cfg!(unix) {
            bail!("--env-file works on macOS and Linux only");
        }
        private_folder(base)?;
        let base = &base.canonicalize()?;
        sweep(base);
        if let Some(l) = link {
            free(base, l)?;
        }
        let dir = base.join(format!("{}-{}", std::process::id(), uuid::Uuid::new_v4().simple()));
        let mut c = Command::new("/bin/sh");
        c.args(["-c", GUARD, "gm-env-file"]).arg(&dir).arg(link.unwrap_or(Path::new("")));
        c.current_dir("/").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null());
        // Its own group: Ctrl-C and a cancelled job stop the command's, and this one outlives it.
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut c, 0);
        let guard = c.spawn().context("starting the process that removes the env file")?;
        // From here on, whatever happens, both are removed.
        let f = EnvFile { dir, guard: Some(guard) };
        private_folder(&f.dir)?;
        crate::files::write_private(&f.path(), dotenv(items).as_bytes())?;
        #[cfg(unix)]
        if let Some(l) = link {
            std::os::unix::fs::symlink(f.path(), l).with_context(|| format!("making {}", l.display()))?;
        }
        Ok(f)
    }

    pub fn path(&self) -> PathBuf {
        self.dir.join("env")
    }
}

impl Drop for EnvFile {
    fn drop(&mut self) {
        // Closing its input is what the guard waits for.
        if let Some(mut g) = self.guard.take() {
            drop(g.stdin.take());
            let _ = g.wait();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn private_folder(d: &Path) -> Result<()> {
    std::fs::create_dir_all(d)?;
    #[cfg(unix)]
    std::fs::set_permissions(d, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    Ok(())
}

/// The process a run's folder belongs to, by the folder's name.
fn owner(name: &str) -> Option<i32> {
    name.split_once('-').and_then(|(pid, _)| pid.parse().ok())
}

fn is_running(pid: i32) -> bool {
    #[cfg(unix)]
    // SAFETY: signal 0 only checks that the process exists.
    return unsafe { libc::kill(pid, 0) } == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH);
    #[cfg(not(unix))]
    return pid > 0;
}

/// Remove what runs that ended with the machine left.
fn sweep(base: &Path) {
    for e in std::fs::read_dir(base).into_iter().flatten().flatten() {
        if owner(&e.file_name().to_string_lossy()).is_some_and(|p| !is_running(p)) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// Make sure nothing is at `link`, except what a run that ended left there.
fn free(base: &Path, link: &Path) -> Result<()> {
    let name = link.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    if !name.contains("env") {
        bail!(
            "--env-file {}: the file's name should have `env` in it. Write: gm run --env-file .env.local -- <command>",
            link.display()
        );
    }
    if link.symlink_metadata().is_err() {
        return Ok(());
    }
    let ours = std::fs::read_link(link).ok().and_then(|t| Some(owner(t.strip_prefix(base).ok()?.to_str()?)));
    match ours.flatten() {
        Some(p) if is_running(p) => bail!("{} belongs to another gm run that is still going", link.display()),
        Some(_) => Ok(std::fs::remove_file(link)?),
        None => bail!(
            "{} exists, and gm doesn't replace it. Move it away, or leave out the path and give the program $GITTEM_ENV_FILE",
            link.display()
        ),
    }
}

/// `items` as an env file that the common readers (dotenv for Node, Python and Ruby, Next.js,
/// Vite, Docker Compose) take apart the same way.
pub(super) fn dotenv(items: &BTreeMap<String, Item>) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "_./:@%+=,?-".contains(c);
    let mut out = String::new();
    for (k, i) in items {
        let v = &i.value;
        let v = if v.chars().all(plain) {
            v.clone()
        } else if !v.contains(['\'', '\n', '\r']) {
            format!("'{v}'")
        } else {
            let v = v.replace('\\', "\\\\").replace('"', "\\\"").replace('$', "\\$");
            format!("\"{}\"", v.replace('\n', "\\n").replace('\r', "\\r"))
        };
        out.push_str(&format!("{k}={v}\n"));
    }
    out
}

/// The names whose values no quoting carries to every reader: a `'` or several lines, together
/// with a character that Node's reader and the others take differently inside `"`.
pub(super) fn ambiguous(items: &BTreeMap<String, Item>) -> Vec<&str> {
    let odd = |v: &str| v.contains(['\'', '\n', '\r']) && v.contains(['"', '$', '\\']);
    items.iter().filter(|(_, i)| odd(&i.value)).map(|(n, _)| n.as_str()).collect()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn items() -> BTreeMap<String, Item> {
        let all = [
            ("URL", "postgres://app:pw@db.example:5432/shop?sslmode=require"),
            ("SPACED", "two words # $HOME"),
            ("QUOTED", "it's \"$5\""),
            ("LINES", "a\nb"),
            ("EMPTY", ""),
            ("BACK", "a\\b c"),
        ];
        all.map(|(k, v)| (k.into(), Item { value: v.into(), from: "x".into(), kind: "stage".into() })).into()
    }

    fn scratch() -> PathBuf {
        let d = std::env::temp_dir().join(format!("gm-envfile-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn values_are_quoted_only_where_they_have_to_be() {
        assert_eq!(
            dotenv(&items()),
            "BACK='a\\b c'\nEMPTY=\nLINES=\"a\\nb\"\nQUOTED=\"it's \\\"\\$5\\\"\"\nSPACED='two words # $HOME'\nURL=postgres://app:pw@db.example:5432/shop?sslmode=require\n"
        );
        assert_eq!(ambiguous(&items()), ["QUOTED"]);
    }

    #[test]
    fn only_the_owner_reads_it_and_it_goes_with_the_run() {
        let d = scratch();
        let link = d.join(".env.local");
        let f = EnvFile::within(&d.join("run"), &items(), Some(&link)).unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&f.path()), mode(&f.dir)), (0o600, 0o700));
        assert!(std::fs::read_to_string(&link).unwrap().contains("URL=postgres://"));
        // A second run doesn't take the first one's place.
        assert!(EnvFile::within(&d.join("run"), &items(), Some(&link)).is_err());
        assert!(link.exists());
        let dir = f.dir.clone();
        drop(f);
        assert!(!dir.exists() && link.symlink_metadata().is_err());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn it_goes_when_gm_is_killed() {
        let d = scratch();
        let link = d.join(".env");
        let mut f = EnvFile::within(&d.join("run"), &items(), Some(&link)).unwrap();
        // What the end of gm does, without the cleanup in Drop.
        let mut guard = f.guard.take().unwrap();
        drop(guard.stdin.take());
        guard.wait().unwrap();
        assert!(!f.dir.exists() && link.symlink_metadata().is_err());
        drop(f);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn it_replaces_no_file_but_what_an_ended_run_left() {
        let d = scratch();
        let base = d.join("run");
        let link = d.join(".env");
        std::fs::write(&link, "MINE=1\n").unwrap();
        assert!(EnvFile::within(&base, &items(), Some(&link)).is_err());
        assert_eq!(std::fs::read_to_string(&link).unwrap(), "MINE=1\n");
        std::fs::remove_file(&link).unwrap();
        // A process that has ended.
        let mut gone = Command::new("true").spawn().unwrap();
        gone.wait().unwrap();
        let old = base.canonicalize().unwrap().join(format!("{}-old", gone.id()));
        std::fs::create_dir_all(&old).unwrap();
        std::os::unix::fs::symlink(old.join("env"), &link).unwrap();
        let f = EnvFile::within(&base, &items(), Some(&link)).unwrap();
        assert!(!old.exists() && link.exists());
        drop(f);
        assert!(EnvFile::within(&base, &items(), Some(&d.join("make"))).is_err(), "a command, not a file");
        std::fs::remove_dir_all(&d).unwrap();
    }
}

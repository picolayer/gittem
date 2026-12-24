//! Postgres databases that commands create and drop, each with the server it's on: the options,
//! the address or the `PG…` variables that name it, and the container the command ran in. A drop
//! undoes a creation only on the same server, since another one may have a database of that name.
//! Passwords are left out of everything kept here.

use std::sync::LazyLock;

use regex::Regex;

use super::{Effect, effect, line, vars};
use crate::text::{OUTPUT, ShellCommand, is_assignment, shell_commands, steps, wrapper_options};

/// A quoted name, or a plain one, which Postgres reads as lower case.
static SQL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\b(create|drop)\s+database\s+(?:if\s+(?:not\s+)?exists\s+)?(?:"([^"]+)"|([\w$]+))"#).unwrap()
});
/// The variables that say which server, and who connects.
const PG: &[&str] = &["PGHOST", "PGHOSTADDR", "PGPORT", "PGUSER", "PGSERVICE", "PGSERVICEFILE"];

#[derive(Debug, Clone, Default)]
struct Server {
    /// What the program runs in: `docker exec garden-db`, `sudo -u postgres`.
    inside: Vec<String>,
    /// `PGPORT=5433`.
    env: Vec<String>,
    /// `-h localhost`, `--port=5433`, as they were given.
    options: Vec<String>,
    /// `postgres://localhost:5433/postgres`, or `host=localhost port=5433`.
    address: Option<String>,
    /// The connection is set in a file or by another program, which isn't read here.
    hidden: bool,
}

struct Act {
    /// Which of the commands.
    n: usize,
    create: bool,
    name: String,
    on: Server,
}

/// What `commands` created and didn't drop again, each with the number of its command.
pub(super) fn created(commands: &[ShellCommand], output: &str) -> Vec<(usize, Effect)> {
    let acts = acts(commands);
    let left = acts
        .iter()
        .enumerate()
        .filter(|(i, a)| a.create && !acts[i + 1..].iter().any(|d| !d.create && d.name == a.name && d.on.same(&a.on)));
    left.filter(|(_, a)| !refused(&a.name, output)).map(|(_, a)| (a.n, a.effect())).collect()
}

/// It was there before, so it isn't this command's to drop; or no server answered.
fn refused(name: &str, output: &str) -> bool {
    output.contains(&format!("database \"{name}\" already exists"))
        || output.contains("createdb: error: connection to server")
        || output.contains("psql: error: connection to server")
}

/// Whether `command` drops the database of a `database` effect.
pub(super) fn dropped(command: &str, e: &Effect) -> bool {
    let made = e.undo.as_deref().and_then(undo);
    // Its server isn't known: a drop of that name in the same session is taken to be of it.
    let name = made.as_ref().map(|m| m.name.as_str()).or_else(|| e.what.split('`').nth(1));
    acts(&crate::text::expanded(command))
        .iter()
        .any(|d| !d.create && Some(d.name.as_str()) == name && made.as_ref().is_none_or(|m| d.on.same(&m.on)))
}

/// Whether a command line may drop one, cheaply.
pub(super) fn may_drop(command: &str) -> bool {
    let c = command.to_ascii_lowercase();
    c.contains("dropdb") || (c.contains("drop") && c.contains("database"))
}

/// How to ask the server of an undo for its databases.
pub(super) struct Question {
    pub(super) words: Vec<String>,
    pub(super) name: String,
    /// The port or the container is named. Otherwise it's the default server of the agent's
    /// shell, which may not be the hub's: a database missing there says nothing.
    pub(super) named: bool,
}

pub(super) fn question(undo_line: &str) -> Option<Question> {
    let Act { name, on, .. } = undo(undo_line)?;
    // `sudo` may ask for a password.
    if !on.local() || on.inside.iter().any(|w| w.ends_with("sudo")) {
        return None;
    }
    let mut words = on.program("psql", true);
    words.extend(on.options.iter().cloned());
    words.extend(["-w", "-lqtA"].map(String::from));
    if let Some(a) = &on.address {
        words.extend(["-d".to_string(), a.clone()]);
    }
    Some(Question { words, name, named: !on.inside.is_empty() || on.place().1.is_some() })
}

/// Whether what `psql -lqtA` printed has the database.
pub(super) fn lists(list: &str, name: &str) -> bool {
    list.lines().any(|l| l.split('|').next() == Some(name))
}

fn undo(line: &str) -> Option<Act> {
    acts(&shell_commands(line)).into_iter().find(|a| !a.create)
}

impl Act {
    fn effect(&self) -> Effect {
        let mut what = format!("created database `{}`", self.name);
        if self.on.hidden {
            what.push_str(" (on which server isn't in the command, so there's no undo to give)");
            return effect("database", what, None);
        }
        let mut words = self.on.program("dropdb", false);
        words.extend(self.on.options.iter().cloned());
        if let Some(a) = &self.on.address {
            words.push(format!("--maintenance-db={a}"));
        }
        words.push(self.name.clone());
        let mut text = line(&words.iter().map(String::as_str).collect::<Vec<_>>());
        // `quote` would quote the whole of `PGHOST=/a b`, which is then no assignment.
        if self.on.inside.is_empty() && !self.on.env.is_empty() {
            let env: Vec<String> = self
                .on
                .env
                .iter()
                .filter_map(|a| a.split_once('='))
                .map(|(k, v)| format!("{k}={}", super::quote(v)))
                .collect();
            let rest: Vec<&str> = words[env.len()..].iter().map(String::as_str).collect();
            text = format!("{} {}", env.join(" "), line(&rest));
        }
        // Compose finds its project by the folder.
        let here = self.on.inside.iter().any(|w| w == "compose" || w == "docker-compose");
        vars::unknown(Effect { here, ..effect("database", what, Some(text)) })
    }
}

impl Server {
    /// The words that run `prog` where the first one ran. `exec`: without a shell, which is what
    /// reads assignments.
    fn program(&self, prog: &str, exec: bool) -> Vec<String> {
        let mut words = self.inside.clone();
        if !self.env.is_empty() && (exec || !self.inside.is_empty()) {
            words.push("env".into());
        }
        words.extend(self.env.iter().cloned());
        words.push(prog.into());
        words
    }

    /// The container, and the host and port in the address, the options or the variables.
    fn place(&self) -> (Option<String>, Option<String>) {
        let (mut host, mut port) = (None, None);
        for (k, v) in self.env.iter().filter_map(|a| a.split_once('=')) {
            match k {
                "PGHOST" | "PGHOSTADDR" => host = Some(v.to_string()),
                "PGPORT" => port = Some(v.to_string()),
                _ => {}
            }
        }
        for (k, v) in options(&self.options.iter().map(String::as_str).collect::<Vec<_>>(), CONNECT).0 {
            match k.as_str() {
                "-h" | "--host" => host = v,
                "-p" | "--port" => port = v,
                _ => {}
            }
        }
        if let Some(a) = &self.address {
            let (h, p) = address_place(a);
            host = h.or(host);
            port = p.or(port);
        }
        (host, port)
    }

    /// Whether it's surely on this machine. gm doesn't connect to another one by itself: that
    /// would use the person's saved passwords on a server that may be in production.
    fn local(&self) -> bool {
        let here = |h: &str| matches!(h, "" | "localhost" | "127.0.0.1" | "::1" | "[::1]") || h.starts_with('/');
        let env = self.env.iter().filter_map(|a| a.split_once('=')).all(|(k, v)| match k {
            "PGHOST" | "PGHOSTADDR" => here(v),
            "PGSERVICE" | "PGSERVICEFILE" => false,
            _ => true,
        });
        // Either can send the connection elsewhere than the host says.
        let plain = self.address.as_deref().is_none_or(|a| !a.contains("hostaddr") && !a.contains("service"));
        let engine = self.inside.iter().any(|w| {
            w.starts_with("-H") || w.starts_with("-c") || w.starts_with("--host") || w.starts_with("--context")
        });
        env && plain && !engine && self.place().0.is_none_or(|h| here(&h))
    }

    fn same(&self, other: &Server) -> bool {
        let key = |s: &Server| {
            let (host, port) = s.place();
            // `/tmp` is a folder with the local server's socket.
            let host = host.filter(|h| !matches!(h.as_str(), "" | "localhost" | "127.0.0.1" | "::1" | "[::1]"));
            let service = s.env.iter().find(|a| a.starts_with("PGSERVICE=")).cloned();
            (s.container(), host.filter(|h| !h.starts_with('/')), port.unwrap_or_else(|| "5432".into()), service)
        };
        self.hidden == other.hidden && key(self) == key(other)
    }

    /// `docker exec -u postgres garden-db` and `docker exec garden-db` are one server.
    fn container(&self) -> Option<String> {
        self.inside.last().filter(|_| self.inside.iter().any(|w| w == "exec")).cloned()
    }
}

/// The host and the port in `postgres://me@localhost:5433/postgres?…` or `host=… port=…`.
fn address_place(a: &str) -> (Option<String>, Option<String>) {
    let some = |s: &str| Some(s.to_string()).filter(|s| !s.is_empty());
    let Some((_, rest)) = a.split_once("://") else {
        let of = |k: &str| a.split_whitespace().find_map(|w| w.strip_prefix(k)?.strip_prefix('=')).and_then(some);
        return (of("host").or_else(|| of("hostaddr")), of("port"));
    };
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    let server = path.split('/').next().unwrap_or("");
    let server = server.rsplit_once('@').map_or(server, |(_, s)| s);
    let (host, port) = match server.rsplit_once(':') {
        Some((h, p)) if !p.contains(']') => (some(h), some(p)),
        _ => (some(server), None),
    };
    let of = |k: &str| query.split('&').find_map(|w| w.strip_prefix(k)?.strip_prefix('=')).and_then(some);
    (of("host").or(host), of("port").or(port))
}

/// An address without its password. None for one whose parts can't be told apart.
fn without_password(a: &str) -> Option<String> {
    let Some((scheme, rest)) = a.split_once("://") else {
        if a.contains(['\'', '\\']) || a.contains(" =") || a.contains("= ") {
            return None;
        }
        let keep = |w: &&str| !w.starts_with("password=") && !w.starts_with("sslpassword=");
        return Some(a.split_whitespace().filter(keep).collect::<Vec<_>>().join(" "));
    };
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    // The user and password end at the last `@` before the path; a `/` in a password would have
    // to be written `%2F`, but isn't always.
    let path = match path.rsplit_once('@') {
        Some((who, server)) => {
            let user = who.split(':').next().unwrap_or("");
            if user.is_empty() { server.to_string() } else { format!("{user}@{server}") }
        }
        None => path.to_string(),
    };
    let query: Vec<&str> =
        query.split('&').filter(|w| !w.is_empty() && !w.to_ascii_lowercase().contains("password")).collect();
    let query = if query.is_empty() { String::new() } else { format!("?{}", query.join("&")) };
    Some(format!("{scheme}://{path}{query}"))
}

/// What each command does, with the variables exported before it.
fn acts(commands: &[ShellCommand]) -> Vec<Act> {
    let mut out = Vec::new();
    // Each with the subshells it's set in.
    let mut exported: Vec<(Vec<usize>, String)> = Vec::new();
    let mut hidden: Vec<Vec<usize>> = Vec::new();
    for (n, c) in commands.iter().enumerate() {
        let words: Vec<&str> = c.words.iter().map(String::as_str).collect();
        let words = &words[words.iter().take_while(|w| keyword(w)).count()..];
        let holds = |at: &[usize]| c.subshells.starts_with(at);
        match words {
            [] => continue,
            ["export", set @ ..] => {
                if set.iter().any(|w| w.contains(OUTPUT) && !is_assignment(w)) {
                    hidden.push(c.subshells.clone());
                }
                exported.extend(set.iter().filter(|w| is_pg(w)).map(|w| (c.subshells.clone(), w.to_string())));
                continue;
            }
            ["unset", names @ ..] => {
                exported.retain(|(_, a)| !names.iter().any(|n| a.split('=').next() == Some(n)));
                continue;
            }
            // A virtual environment's or a version manager's script sets nothing of Postgres's.
            ["source" | ".", file, ..] if file.ends_with("activate") || file.ends_with("nvm.sh") => continue,
            ["source" | "." | "eval", ..] => {
                hidden.push(c.subshells.clone());
                continue;
            }
            // Reaches a program only if the variable was exported before.
            _ if words.iter().all(|w| is_assignment(w)) => {
                if words.iter().any(|w| is_pg(w)) {
                    hidden.push(c.subshells.clone());
                }
                continue;
            }
            _ => {}
        }
        let mut on = Server { hidden: hidden.iter().any(|h| holds(h)), ..Default::default() };
        for (_, a) in exported.iter().filter(|(at, _)| holds(at)) {
            on.set(a);
        }
        read(words, on, n, 0, &mut out);
    }
    out
}

fn keyword(w: &str) -> bool {
    matches!(w, "if" | "then" | "else" | "elif" | "while" | "until" | "do" | "!" | "{")
}

fn is_pg(w: &str) -> bool {
    w.split_once('=').is_some_and(|(k, _)| PG.contains(&k))
}

fn read(words: &[&str], mut on: Server, n: usize, depth: usize, out: &mut Vec<Act>) {
    let mut rest = words;
    while let Some((w, tail)) = rest.split_first() {
        let prog = w.rsplit('/').next().unwrap_or(w);
        rest = match prog {
            _ if is_assignment(w) => {
                on.set(w);
                tail
            }
            "time" | "exec" | "command" | "nohup" | "setsid" => tail,
            "env" if tail.first().is_none_or(|t| !t.starts_with('-')) => tail,
            "timeout" | "nice" => &tail[wrapper_options(prog, tail)..],
            "sudo" => {
                let (_, after) = before(tail, Known { short: "ughpCT", long: &["--user", "--group"], first: true });
                // It leaves out the variables set before it.
                on.hidden |= !on.env.is_empty();
                on.env.clear();
                on.inside.push((*w).into());
                on.inside.extend(tail[..tail.len() - after.len()].iter().map(|w| w.to_string()));
                &tail[tail.len() - after.len()..]
            }
            // They set variables from somewhere else and run the rest.
            "dotenv" | "direnv" | "op" | "doppler" | "infisical" | "chamber" | "gm" | "gittem" | "mise" => {
                on.hidden = true;
                match tail.iter().position(|w| matches!(*w, "createdb" | "dropdb" | "psql" | "docker")) {
                    Some(i) => &tail[i..],
                    None => return,
                }
            }
            "docker" | "podman" | "docker-compose" => match container(rest, &mut on) {
                Some(cmd) => cmd,
                None => return,
            },
            "sh" | "bash" if !on.inside.is_empty() && depth < 3 => {
                if let [flag, script, ..] = tail
                    && flag.starts_with('-')
                    && flag.ends_with('c')
                {
                    for c in steps(script) {
                        read(&c.words.iter().map(String::as_str).collect::<Vec<_>>(), on.clone(), n, depth + 1, out);
                    }
                }
                return;
            }
            "createdb" | "dropdb" | "psql" => return client(prog, tail, on, n, out),
            _ => return,
        };
    }
}

const CONNECT: Known = Known { short: "hpU", long: &["--host", "--port", "--username"], first: false };
const CREATEDB: Known = Known {
    short: "hpUDElOT",
    long: &[
        "--host",
        "--port",
        "--username",
        "--maintenance-db",
        "--tablespace",
        "--encoding",
        "--locale",
        "--owner",
        "--template",
        "--strategy",
        "--lc-collate",
        "--lc-ctype",
        "--icu-locale",
        "--icu-rules",
        "--locale-provider",
        "--builtin-locale",
    ],
    first: false,
};
const PSQL: Known = Known {
    short: "hpUcdfvPFoRTL",
    long: &[
        "--host",
        "--port",
        "--username",
        "--command",
        "--dbname",
        "--file",
        "--set",
        "--variable",
        "--pset",
        "--field-separator",
        "--output",
        "--record-separator",
        "--table-attr",
        "--log-file",
    ],
    first: false,
};

fn client(prog: &str, args: &[&str], mut on: Server, n: usize, out: &mut Vec<Act>) {
    let (given, names) = options(args, if prog == "psql" { PSQL } else { CREATEDB });
    if given.iter().any(|(k, _)| matches!(k.as_str(), "--help" | "--version" | "-V" | "-?")) {
        return;
    }
    let mut sql = Vec::new();
    let mut address = None;
    for (k, v) in given {
        let Some(v) = v else { continue };
        match k.as_str() {
            "-h" | "-p" | "-U" => on.options.extend([k, v]),
            "--host" | "--port" | "--username" => on.options.push(format!("{k}={v}")),
            "-c" | "--command" => sql.push(v),
            "--maintenance-db" | "--dbname" => address = Some(v),
            "-d" if prog == "psql" => address = Some(v),
            _ => {}
        }
    }
    if prog == "psql" {
        // `psql [database [user]]`.
        let mut names = names.iter();
        if address.is_none() {
            address = names.next().map(|a| a.to_string());
        }
        if let Some(user) = names.next().filter(|_| !on.options.iter().any(|o| o == "-U")) {
            on.options.extend(["-U".to_string(), user.to_string()]);
        }
    }
    let mut unread = false;
    // A database's plain name is on the same server; an address, or a variable, may not be.
    if let Some(a) = address.filter(|a| a.contains("://") || a.contains(['=', '$'])) {
        on.address = without_password(&a);
        unread = on.address.is_none();
    }
    // Naming the port and the host is enough, whatever the variables say.
    let (host, port) = on.place();
    if host.is_some() && port.is_some() {
        on.hidden &= on.address.is_none() && on.options.is_empty();
    }
    on.hidden |= unread;
    let mut act = |create: bool, name: String| out.push(Act { n, create, name, on: on.clone() });
    if prog == "psql" {
        for s in &sql {
            for c in SQL.captures_iter(s) {
                let name = c.get(2).map(|q| q.as_str().to_string()).unwrap_or_else(|| c[3].to_lowercase());
                act(c[1].eq_ignore_ascii_case("create"), name);
            }
        }
    } else if let Some(name) = names.first() {
        act(prog == "createdb", name.to_string());
    }
}

impl Server {
    fn set(&mut self, assignment: &str) {
        if is_pg(assignment) {
            let name = assignment.split('=').next().unwrap_or("");
            self.env.retain(|a| a.split('=').next() != Some(name));
            self.env.push(assignment.into());
        }
    }
}

/// `docker exec …` and `docker compose exec …`: the command that runs inside, with what runs it
/// kept in `on` without a terminal and without other variables.
fn container<'a, 'b>(words: &'a [&'b str], on: &mut Server) -> Option<&'a [&'b str]> {
    const DOCKER: Known =
        Known { short: "Hcl", long: &["--host", "--context", "--config", "--log-level"], first: true };
    const COMPOSE: Known = Known {
        short: "fp",
        long: &[
            "--file",
            "--project-name",
            "--profile",
            "--env-file",
            "--project-directory",
            "--parallel",
            "--ansi",
            "--progress",
        ],
        first: true,
    };
    const EXEC: Known = Known {
        short: "euw",
        long: &["--env", "--user", "--workdir", "--env-file", "--index", "--detach-keys"],
        first: true,
    };
    let mut rest = before(&words[1..], if words[0] == "docker-compose" { COMPOSE } else { DOCKER }).1;
    match rest.first() {
        Some(&"compose") => rest = before(&rest[1..], COMPOSE).1,
        Some(&"container") => rest = &rest[1..],
        _ => {}
    }
    if rest.first() != Some(&"exec") {
        return None;
    }
    on.inside.extend(words[..words.len() - rest.len() + 1].iter().map(|w| w.to_string()));
    let (given, after) = before(&rest[1..], EXEC);
    // The variables of this machine's shell don't reach inside.
    on.env.clear();
    on.hidden = false;
    for (k, v) in given {
        match (k.as_str(), v) {
            ("-e" | "--env", Some(v)) if is_pg(&v) => on.inside.extend(["-e".to_string(), v]),
            // Passed on from this machine's shell, with a value that isn't known.
            ("-e" | "--env", Some(v)) => on.hidden |= PG.contains(&v.as_str()),
            ("--env-file", _) => on.hidden = true,
            ("-u" | "--user", Some(v)) => on.inside.extend(["-u".to_string(), v]),
            ("--index", Some(v)) => on.inside.push(format!("--index={v}")),
            ("-T" | "--no-TTY", _) => on.inside.push("-T".into()),
            _ => {}
        }
    }
    let (name, cmd) = after.split_first()?;
    on.inside.push((*name).into());
    Some(cmd)
}

/// The options of a program that take a value.
#[derive(Clone, Copy)]
struct Known {
    short: &'static str,
    long: &'static [&'static str],
    /// The options end at the first word that isn't one: what follows is another command.
    first: bool,
}

type Given = Vec<(String, Option<String>)>;

/// The options before another command, and that command's words.
fn before<'a, 'b>(words: &'a [&'b str], known: Known) -> (Given, &'a [&'b str]) {
    let (given, rest) = options(words, Known { first: true, ..known });
    (given, &words[words.len() - rest.len()..])
}

/// The options given (`-h x`, `-hx`, `-qAtc x`, `--port 1`, `--port=1`), and the other words.
fn options<'a>(words: &[&'a str], known: Known) -> (Given, Vec<&'a str>) {
    let mut given: Given = Vec::new();
    let mut names = Vec::new();
    let mut i = 0;
    while let Some(w) = words.get(i) {
        i += 1;
        if *w == "--" {
            names.extend(&words[i..]);
            break;
        }
        if let Some(long) = w.strip_prefix("--") {
            match long.split_once('=') {
                Some((k, v)) => given.push((format!("--{k}"), Some(v.into()))),
                None if known.long.contains(w) => {
                    given.push((w.to_string(), words.get(i).map(|v| v.to_string())));
                    i += 1;
                }
                None => given.push((w.to_string(), None)),
            }
        } else if let Some(short) = w.strip_prefix('-').filter(|s| !s.is_empty()) {
            for (at, c) in short.char_indices() {
                if !known.short.contains(c) {
                    given.push((format!("-{c}"), None));
                    continue;
                }
                let joined = &short[at + c.len_utf8()..];
                let value = if joined.is_empty() {
                    i += 1;
                    words.get(i - 1).map(|v| v.to_string())
                } else {
                    Some(joined.to_string())
                };
                given.push((format!("-{c}"), value));
                break;
            }
        } else if known.first {
            names.extend(&words[i - 1..]);
            break;
        } else {
            names.push(*w);
        }
    }
    (given, names)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effects::{may_undo, recognize};

    /// The undo offered, or what is said without one.
    fn made(cmd: &str) -> Vec<String> {
        recognize(cmd, "").into_iter().map(|e| e.undo.unwrap_or(e.what)).collect()
    }

    #[test]
    fn the_undo_goes_to_the_server_it_was_made_on() {
        for (cmd, undo) in [
            ("createdb -h localhost -p 5433 a3", "dropdb -h localhost -p 5433 a3"),
            ("PGPORT=5433 createdb a1", "PGPORT=5433 dropdb a1"),
            ("export PGPORT=5433; createdb a6", "PGPORT=5433 dropdb a6"),
            ("P=5433; createdb beds -p $P", "dropdb -p 5433 beds"),
            ("env PGPASSWORD=soil PGHOST=db.internal createdb a7", "PGHOST=db.internal dropdb a7"),
            ("createdb --port=5433 --host=localhost a2", "dropdb --port=5433 --host=localhost a2"),
            ("createdb --port 5433 -O gardener a2", "dropdb --port=5433 a2"),
            (
                "psql postgres://localhost:5433/postgres -c 'create database b2'",
                "dropdb --maintenance-db=postgres://localhost:5433/postgres b2",
            ),
            (
                "psql 'postgres://me:s0il@db.internal/postgres?sslmode=require&password=x' -c 'CREATE DATABASE b3'",
                "dropdb '--maintenance-db=postgres://me@db.internal/postgres?sslmode=require' b3",
            ),
            (
                "psql -d 'host=db.internal password=s0il port=5433' -c 'CREATE DATABASE b4'",
                "dropdb '--maintenance-db=host=db.internal port=5433' b4",
            ),
            ("psql -U me -qAtc 'CREATE DATABASE \"Beds\"' postgres", "dropdb -U me Beds"),
            ("psql -c 'CREATE DATABASE Beds'", "dropdb beds"),
            ("docker exec -it garden-db createdb -U postgres beds", "docker exec garden-db dropdb -U postgres beds"),
            (
                "PGPORT=1 docker exec -e PGPASSWORD=x -e PGPORT=2 garden-db psql -c 'CREATE DATABASE soil'",
                "docker exec -e PGPORT=2 garden-db dropdb soil",
            ),
            (
                "docker compose -p garden exec -T db sh -c 'PGPORT=5433 createdb soil'",
                "docker compose -p garden exec -T db env PGPORT=5433 dropdb soil",
            ),
            ("sudo -u postgres createdb soil", "sudo -u postgres dropdb soil"),
            // One made in a subshell with its own variables, and one after it.
            ("(export PGPORT=5433; createdb a); createdb b", "PGPORT=5433 dropdb a"),
        ] {
            assert_eq!(made(cmd)[0], undo, "{cmd}");
        }
        assert_eq!(made("(export PGPORT=5433; createdb a); createdb b")[1], "dropdb b");
    }

    #[test]
    fn without_a_certain_server_there_is_no_undo() {
        for cmd in [
            "source .env && createdb beds",
            "eval \"$(cat env.sh)\"; createdb beds",
            "export $(cat .env) && createdb beds",
            "PGPORT=5433; createdb beds",
            "dotenv -- createdb beds",
            "PGPORT=5433 sudo createdb beds",
            "docker exec --env-file x.env garden-db createdb beds",
            "psql \"$GARDEN_URL\" -c 'CREATE DATABASE beds'",
        ] {
            let e = recognize(cmd, "").remove(0);
            assert!(e.undo.is_none() && e.what.starts_with("created database `beds` ("), "{cmd}: {e:?}");
            assert!(e.undone_by("psql -c 'DROP DATABASE beds'") && !e.undone_by("dropdb soil"), "{cmd}");
        }
        // The command names it, or the script has nothing to do with it.
        assert_eq!(made("source .env; createdb -h db.internal -p 5432 a"), ["dropdb -h db.internal -p 5432 a"]);
        assert_eq!(made("source .venv/bin/activate && createdb beds"), ["dropdb beds"]);
    }

    #[test]
    fn a_drop_on_the_same_server_undoes_it() {
        let undone = |made: &str, by: &str| recognize(made, "")[0].undone_by(by);
        for (made, by) in [
            ("createdb beds", "psql -c 'DROP DATABASE beds'"),
            ("createdb beds", "psql -h localhost -p 5432 -c 'drop database if exists \"beds\" with (force)'"),
            ("PGPORT=5433 createdb beds", "psql postgres://127.0.0.1:5433/postgres -c 'DROP DATABASE beds;'"),
            (
                "docker exec db createdb -U me beds",
                "docker exec -u postgres db psql -U postgres -c 'DROP DATABASE beds'",
            ),
            ("docker exec db createdb beds", "docker exec -i db dropdb --if-exists --force beds"),
        ] {
            assert!(may_undo(by) && undone(made, by), "{made} / {by}");
        }
        for (made, by) in [
            ("createdb beds", "dropdb -p 5433 beds"),
            ("createdb beds", "docker exec db dropdb beds"),
            ("docker exec db createdb beds", "docker exec other dropdb beds"),
            ("createdb beds", "dropdb beds_old"),
            ("createdb beds", "psql -c 'CREATE DATABASE beds'"),
        ] {
            assert!(!undone(made, by), "{made} / {by}");
        }
        assert_eq!(made("createdb beds && make test; psql -c 'DROP DATABASE beds'"), [""; 0]);
        assert_eq!(made("export PGPORT=1; createdb beds && make test; dropdb beds"), [""; 0]);
        assert_eq!(made("dropdb beds; createdb beds"), ["dropdb beds"]);
        assert_eq!(made("psql -c 'DROP DATABASE IF EXISTS beds' -c 'CREATE DATABASE beds'"), ["dropdb beds"]);
    }

    #[test]
    fn one_that_was_there_before_isnt_made() {
        let out = "createdb: error: database creation failed: ERROR:  database \"beds\" already exists";
        assert!(recognize("createdb beds || true", out).is_empty());
    }

    #[test]
    fn asks_the_same_server_for_its_databases() {
        let ask = |undo: &str| question(undo).map(|q| (q.words.join(" "), q.named));
        assert_eq!(ask("dropdb beds"), Some(("psql -w -lqtA".into(), false)));
        assert_eq!(ask("PGPORT=5433 dropdb beds"), Some(("env PGPORT=5433 psql -w -lqtA".into(), true)));
        assert_eq!(ask("docker exec db dropdb -U me beds"), Some(("docker exec db psql -U me -w -lqtA".into(), true)));
        assert_eq!(
            ask("dropdb --maintenance-db=postgres://localhost:5433/postgres beds"),
            Some(("psql -w -lqtA -d postgres://localhost:5433/postgres".into(), true))
        );
        // Never one on another machine.
        for undo in [
            "dropdb -h db.example.com beds",
            "PGHOST=db.example.com dropdb beds",
            "PGSERVICE=garden dropdb beds",
            "dropdb --maintenance-db=postgres://db.example.com/postgres beds",
            "dropdb '--maintenance-db=host=localhost,db.example.com' beds",
            "dropdb '--maintenance-db=host=localhost hostaddr=192.0.2.1' beds",
            "docker --context garden exec db dropdb beds",
            "docker -H tcp://192.0.2.1:2375 exec db dropdb beds",
        ] {
            assert_eq!(ask(undo), None, "{undo}");
        }
        assert_eq!(ask("sudo -u postgres dropdb beds"), None);
        let list = "beds|me|UTF8|libc|C|C|||\npostgres|me|UTF8|libc|C|C|||=c/me\n";
        assert!(lists(list, "beds") && !lists(list, "bed"));
    }
}

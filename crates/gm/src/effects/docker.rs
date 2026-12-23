//! What `docker` and `podman` leave: containers, volumes, networks and downloaded images.

use std::sync::LazyLock;

use regex::Regex;

use super::{CONTAINER_ID, Effect, effect, find, has, option, positional, quote};

/// What `docker run` and `docker pull` print once an image is there that wasn't.
static DOWNLOADED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^Status: Downloaded newer image for (\S+)\s*$").unwrap());

const RUN_VALUES: &[&str] = &[
    "--name",
    "-p",
    "--publish",
    "-e",
    "--env",
    "-v",
    "--volume",
    "--network",
    "--env-file",
    "-w",
    "--workdir",
    "--entrypoint",
    "-u",
    "--user",
    "--platform",
    "--restart",
    "-l",
    "--label",
    "--mount",
    "--hostname",
    "-h",
];

pub(super) fn one(prog: &str, a: &[&str], output: &str, out: &mut Vec<Effect>) {
    let sub = |i: usize| a.get(i).copied().unwrap_or("");
    match sub(0) {
        "run" => {
            let detached =
                a.iter().any(|w| *w == "--detach" || (w.starts_with('-') && !w.starts_with("--") && w.contains('d')));
            if detached {
                let who = option(a, &["--name"])
                    .map(String::from)
                    .or_else(|| find(&CONTAINER_ID, output).map(|id| id[..12].to_string()));
                let words = positional(&a[1..], RUN_VALUES);
                let image = words.first().copied().unwrap_or("a container");
                let mut e = effect(
                    "container",
                    format!(
                        "started container {}`{image}`",
                        who.as_deref().map(|w| format!("`{w}` of ")).unwrap_or_default()
                    ),
                    who.map(|w| format!("{prog} rm -f {}", quote(&w))),
                );
                e.auto_remove = has(a, &["--rm"]);
                out.push(e);
            }
            for c in DOWNLOADED.captures_iter(output) {
                out.push(image(prog, &c[1]));
            }
        }
        "pull" if !output.contains("Image is up to date") => {
            if let Some(name) = positional(&a[1..], &["--platform"]).first() {
                out.push(image(prog, name));
            }
        }
        "volume" | "network" if sub(1) == "create" => {
            if let Some(name) = positional(&a[2..], &["-d", "--driver", "--label", "-o", "--opt", "--subnet"]).first() {
                out.push(effect(
                    "container",
                    format!("created {} `{name}`", sub(0)),
                    Some(format!("{prog} {} rm {}", sub(0), quote(name))),
                ));
            }
        }
        _ => {}
    }
}

fn image(prog: &str, name: &str) -> Effect {
    effect("image", format!("downloaded image `{name}`"), Some(format!("{prog} rmi {}", quote(name))))
}

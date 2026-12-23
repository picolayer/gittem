//! What an extension asks for, in words, and whether gittem holds it to that. Everything that
//! shows permissions (validate, the trust prompt, the GUI) reads them from here, so none can claim
//! more than is true. When a sandbox or the network allowlist exists, this is where it says so.

use serde::Serialize;

use super::manifest::{Manifest, Repo};

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Permission {
    /// network, repo, secrets or events.
    pub kind: &'static str,
    pub asks: String,
    /// Whether gittem holds the extension to it.
    pub enforced: bool,
    pub note: &'static str,
}

/// The sentence that goes with any list of permissions.
pub const NO_SANDBOX: &str = "There is no sandbox yet: the extension runs as you, and can read, change and send what you can. Trust it as you would any program you run.";

pub fn describe(m: &Manifest) -> Vec<Permission> {
    let p = &m.permissions;
    let list = |v: &[String]| if v.is_empty() { "none".to_string() } else { v.join(", ") };
    let secrets = match (&p.stage, p.secrets.is_empty()) {
        (Some(s), false) => format!("{} (stage {})", list(&p.secrets), crate::text::visible(s)),
        _ => list(&p.secrets),
    };
    vec![
        Permission {
            kind: "network",
            asks: list(&p.network),
            enforced: false,
            note: "gittem doesn't limit which hosts it reaches",
        },
        Permission {
            kind: "repo",
            asks: match p.repo {
                Repo::None => "none",
                Repo::Read => "read",
                Repo::Write => "read and write",
            }
            .into(),
            enforced: false,
            note: "gittem doesn't limit which files it reads or changes",
        },
        Permission {
            kind: "secrets",
            asks: secrets,
            enforced: true,
            note: "gittem gives it these and no others, as .gittem/secrets.yaml allows agents",
        },
        Permission {
            kind: "events",
            asks: list(&p.events),
            enforced: true,
            note: "gittem tells it about these and no others",
        },
    ]
}

/// The permissions as lines for a terminal.
pub fn render(m: &Manifest) -> String {
    let line = |p: &Permission| {
        let how = if p.enforced { "enforced" } else { "NOT enforced" };
        format!("  {:<8} {}\n           {how}: {}\n", p.kind, p.asks, p.note)
    };
    describe(m).iter().map(line).collect()
}

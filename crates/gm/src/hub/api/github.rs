//! What the hub uses of GitHub's request limits, per account, and the GitHub Apps it reads with.

use axum::{
    Json,
    extract::{Path, Query, State},
    http::{StatusCode, header},
    response::{Html, IntoResponse, Redirect, Response},
    routing::get,
};
use serde::Deserialize;
use serde_json::json;

use super::ci::project_or_cwd;
use super::{err, project_err};
use crate::github::{APPS, GitHub, Kind, Need, Usage, Wanted};
use crate::hub::state::SharedHub;
use crate::sysdetect::now_ms;
use crate::text::thousands;

fn minutes(until: u64, now: u64) -> String {
    format!("{} min", until.saturating_sub(now).div_ceil(60_000).max(1))
}

fn api_name(limit: &str) -> &str {
    match limit {
        "core" => "REST",
        "graphql" => "GraphQL",
        other => other,
    }
}

/// The usage as the CLI and agents read it.
fn text(accounts: &[Usage], now: u64) -> String {
    if accounts.is_empty() {
        return "The hub hasn't asked GitHub for anything since it started.".into();
    }
    let mut out = String::new();
    for a in accounts {
        out.push_str(&a.label);
        out.push('\n');
        if let Some(until) = a.waiting_until {
            let what = match a.waiting_for.as_deref() {
                None | Some("*") => String::new(),
                Some(name) => format!("{} ", api_name(name)),
            };
            out.push_str(&format!(
                "  GitHub refused more {what}requests: gittem asks again in {}\n",
                minutes(until, now)
            ));
        }
        for (name, l) in &a.limits {
            let api = api_name(name);
            out.push_str(&format!(
                "  {api}: {} of {} left this hour, starts over in {}\n",
                thousands(l.remaining),
                thousands(l.limit),
                minutes(l.resets_at, now)
            ));
        }
        out.push_str(&format!(
            "  since the hub started: {} requests, {} answered \"not changed\" (GitHub doesn't count those); {} more reads needed no request\n",
            thousands(a.requests),
            thousands(a.unchanged),
            thousands(a.from_cache)
        ));
        if a.refused > 0 {
            out.push_str(&format!("  refused by GitHub: {}\n", thousands(a.refused)));
        }
        if !a.by.is_empty() {
            let by: Vec<String> = a.by.iter().take(5).map(|(what, n)| format!("{what} {}", thousands(*n))).collect();
            out.push_str(&format!("  requests for: {}\n", by.join(", ")));
        }
    }
    if accounts.iter().any(|a| a.kind == Kind::Person) {
        out.push_str(
            "\nYour sign-in's limit is shared with `gh` and your other tools, so its REST and GraphQL numbers include theirs. \
             gittem's reports stop when a fifth of it is left.\n",
        );
    }
    out
}

pub(super) async fn github_usage() -> Response {
    let (accounts, apps) = (crate::github::usage(), APPS.views().await);
    let mut text = text(&accounts, now_ms());
    for a in &apps {
        let state = match a.installed {
            Some(true) => "connected".to_string(),
            Some(false) => format!("not installed on any repository yet: {}", a.install_url),
            None => "GitHub couldn't be asked about it".to_string(),
        };
        text.push_str(&format!("\nThe GitHub App {} of {} (id {}): {state}\n", a.app.name, a.app.owner, a.app.id));
    }
    Json(json!({ "accounts": accounts, "apps": apps, "text": text })).into_response()
}

#[derive(Deserialize)]
pub(super) struct NewApp {
    /// The organization or person it is for; the default is the owner of the project's repository.
    owner: Option<String>,
    /// The owner is a person.
    #[serde(default)]
    personal: bool,
    host: Option<String>,
    project: Option<String>,
    /// Where the command line runs: picks the project when neither is given.
    cwd: Option<String>,
    /// Where the person's browser finds this hub.
    origin: String,
    /// One more app for an owner that has one.
    #[serde(default)]
    extra: bool,
}

/// Start making a GitHub App: a page of this hub that takes the person to GitHub to confirm it.
pub(super) async fn github_app_new(State(hub): State<SharedHub>, Json(b): Json<NewApp>) -> Response {
    let (host, owner, personal) = match b.owner {
        Some(o) => (b.host.unwrap_or_else(|| "github.com".into()), o, b.personal),
        None => {
            let p = match project_or_cwd(&hub, b.project.as_deref(), b.cwd.as_deref()) {
                Ok(p) => p,
                Err(e) => return project_err(e),
            };
            let gh = match GitHub::open(&p.path, "the repository's owner", Need::Now).await {
                Ok(g) => g,
                Err(e) => return err(StatusCode::BAD_REQUEST, format!("{e} Or name the owner.")),
            };
            match gh.get("").await {
                Ok(v) => (gh.repo().host.clone(), gh.repo().owner.clone(), v["owner"]["type"] == "User"),
                Err(e) => return err(StatusCode::BAD_GATEWAY, format!("{e}. Or name the owner.")),
            }
        }
    };
    let origin = b.origin.trim_end_matches('/').to_string();
    let wanted = Wanted { host, owner: owner.clone(), personal, origin: origin.clone(), extra: b.extra };
    match APPS.begin(wanted) {
        Ok(state) => Json(json!({ "owner": owner, "url": format!("{origin}/github-app/new/{state}") })).into_response(),
        Err(e) => err(StatusCode::CONFLICT, e.to_string()),
    }
}

/// Forget an app and delete its key here.
pub(super) async fn github_app_remove(Path(id): Path<u64>) -> Response {
    match APPS.remove(id) {
        Ok(a) => Json(json!({ "removed": a })).into_response(),
        Err(e) => err(StatusCode::NOT_FOUND, format!("{e:#}")),
    }
}

/// The two pages GitHub's redirects need open, without the hub's token: the one-time state in
/// them, which only a signed-in person can have made, stands for it.
pub fn app_pages() -> axum::Router<SharedHub> {
    axum::Router::new().route("/github-app/new/{state}", get(form_page)).route("/github-app/created", get(created_page))
}

fn page(status: StatusCode, body: &str) -> Response {
    let html = format!(
        "<!doctype html><meta charset=utf-8><meta name=viewport content='width=device-width'><title>gittem</title>\
         <body style='font:16px system-ui;max-width:36rem;margin:4rem auto;padding:0 1rem'>{body}"
    );
    let safe = [
        (header::REFERRER_POLICY, "no-referrer"),
        (header::X_FRAME_OPTIONS, "DENY"),
        (header::CACHE_CONTROL, "no-store"),
    ];
    (status, safe, Html(html)).into_response()
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

async fn form_page(Path(state): Path<String>) -> Response {
    let Some((action, manifest)) = APPS.form(&state) else {
        return page(StatusCode::NOT_FOUND, "<p>This link was used or is over an hour old. Connect the app again.");
    };
    page(
        StatusCode::OK,
        &format!(
            "<form method=post action=\"{}\"><input type=hidden name=manifest value=\"{}\">\
             <p>GitHub shows the app next, for you to confirm.<p><button>Go to GitHub</button></form>\
             <script>document.forms[0].submit()</script>",
            escape(&action),
            escape(&manifest.to_string())
        ),
    )
}

#[derive(Deserialize)]
struct Created {
    #[serde(default)]
    code: String,
    #[serde(default)]
    state: String,
}

async fn created_page(Query(q): Query<Created>) -> Response {
    match APPS.created(&q.state, &q.code).await {
        // Next, the person picks the repositories it may read.
        Ok(app) => Redirect::to(&format!("{}/installations/new", app.url)).into_response(),
        Err(e) => {
            page(StatusCode::BAD_REQUEST, &format!("<p>The app couldn't be connected: {}", escape(&format!("{e:#}"))))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::github::Limit;

    #[test]
    fn says_what_is_left_and_when_it_starts_over() {
        let a = Usage {
            id: "person:github.com".into(),
            label: "your sign-in to github.com".into(),
            kind: Kind::Person,
            limits: [("core".to_string(), Limit { limit: 5000, used: 3800, remaining: 1200, resets_at: 600_000 })]
                .into(),
            waiting_until: Some(90_000),
            waiting_for: Some("core".into()),
            requests: 1500,
            unchanged: 900,
            from_cache: 40,
            refused: 2,
            by: vec![("CI report", 1400), ("flaky tests", 100)],
        };
        let t = text(&[a], 0);
        assert!(t.contains("refused more REST requests: gittem asks again in 2 min"), "{t}");
        assert!(t.contains("REST: 1,200 of 5,000 left this hour, starts over in 10 min"), "{t}");
        assert!(t.contains("requests for: CI report 1,400, flaky tests 100"), "{t}");
    }
}

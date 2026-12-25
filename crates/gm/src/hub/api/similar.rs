//! `POST /api/similar`: issues and pull requests like a text, and who is on an issue already.

use std::path::PathBuf;
use std::time::Duration;

use axum::{
    Json,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::json;

use super::{ci::project_or_cwd, err, project_err};
use crate::hub::similar::{Me, on_it};
use crate::hub::state::SharedHub;
use crate::similar::{Kind, Query, numbers};
use crate::sysdetect::now_ms;

#[derive(Deserialize)]
pub(super) struct Asked {
    #[serde(default)]
    title: String,
    #[serde(default)]
    body: String,
    /// An issue or a pull request, instead of a text.
    number: Option<u64>,
    limit: Option<usize>,
    /// Only those with a lower number.
    before: Option<u64>,
    project: Option<String>,
    /// Where the asker runs: picks the project, and the checkout that is their own.
    cwd: Option<PathBuf>,
    /// Seconds to wait for the first read of a repository (default 60).
    wait: Option<u64>,
}

pub(super) async fn similar(State(hub): State<SharedHub>, Json(q): Json<Asked>) -> Response {
    let cwd = q.cwd.as_ref().and_then(|c| c.to_str());
    let p = match project_or_cwd(&hub, q.project.as_deref(), cwd) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    if q.number.is_none() && q.title.trim().is_empty() && q.body.trim().is_empty() {
        return err(StatusCode::BAD_REQUEST, "give a title, a body or a number");
    }
    let answer = move || {
        let read = hub.similar.get(&p, Duration::from_secs(q.wait.unwrap_or(60).min(300)));
        let corpus = read.corpus.as_deref();
        // `gm similar "#412"`, or a text that is about one issue.
        let named = numbers(&q.title);
        let alone = q.title.trim().trim_start_matches('#').parse::<u64>().ok().filter(|_| q.body.is_empty());
        let number = q.number.or(alone).or_else(|| named.first().copied().filter(|_| named.len() == 1));
        let subject = number.and_then(|n| corpus?.get(n));
        let about = Query {
            title: if alone.is_some() { String::new() } else { q.title.clone() },
            body: q.body.clone(),
            number,
            only: None,
            before: q.before,
        };
        let found = corpus.map(|c| c.similar(&about, now_ms(), q.limit.unwrap_or(5).min(50))).unwrap_or_default();
        let root = q.cwd.as_deref().and_then(crate::testruns::folder::checkout);
        let me = Me { session: None, root: root.as_deref() };
        let on = match number.filter(|_| subject.is_none_or(|d| d.kind == Kind::Issue)) {
            Some(n) => on_it(&hub, &p, corpus, n, me),
            None => vec![],
        };
        let of = |k: Kind| corpus.map_or(0, |c| c.docs.iter().filter(|d| d.kind == k).count());
        json!({
            "project": p.id,
            "number": number,
            "title": subject.map(|d| &d.title),
            "state": subject.map(|d| &d.state),
            "on_it": on,
            "similar": found,
            "read": {
                "issues": of(Kind::Issue),
                "pull_requests": of(Kind::PullRequest),
                "at": corpus.map(|c| c.read_at),
                "reading": read.reading,
                "error": read.error,
            },
        })
    };
    match tokio::task::spawn_blocking(answer).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

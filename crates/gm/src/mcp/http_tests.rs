//! MCP over HTTP, against a hub that serves two small repositories.

use super::*;

struct Site {
    dir: PathBuf,
    url: String,
    hub: SharedHub,
    web: String,
    other: String,
}

fn git(dir: &Path, args: &[&str]) {
    let ok = std::process::Command::new("git").current_dir(dir).args(args).output().unwrap().status.success();
    assert!(ok, "git {args:?}");
}

/// A hub serving on a port of its own, with two projects; `web` has a second worktree.
async fn site() -> Site {
    let dir = std::env::temp_dir().join(format!("gm-mcp-http-{}", uuid::Uuid::new_v4().simple()));
    for p in ["web", "other"] {
        let repo = dir.join(p);
        std::fs::create_dir_all(repo.join("src")).unwrap();
        std::fs::write(repo.join("src/cart.py"), format!("def total(items):\n    return sum(items)  # {p}\n")).unwrap();
        std::fs::write(
            repo.join("src/pay.py"),
            "from src.cart import total\n\n\ndef pay(items):\n    return total(items)\n",
        )
        .unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        git(&repo, &["add", "."]);
        git(&repo, &["-c", "user.email=a@b", "-c", "user.name=a", "commit", "-q", "-m", "x"]);
    }
    git(&dir.join("web"), &["worktree", "add", "-q", dir.join("wt").to_str().unwrap(), "-b", "feature"]);
    std::fs::write(dir.join("wt/src/cart.py"), "def total(items):\n    return 0  # feature\n").unwrap();
    let hub = crate::hub::Hub::new("t".into(), "hub-token".into(), Some(dir.join("projects.json")));
    let add = |p: &str| hub.add_project(dir.join(p).to_str().unwrap(), None, true).unwrap();
    let (web, other) = (add("web"), add("other"));
    hub.spawn_index(vec![web.clone(), other.clone()]);
    for _ in 0..200 {
        if web.indexed() && other.indexed() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = l.local_addr().unwrap();
    hub.keys.api.set(at).unwrap();
    let app = crate::hub::served(&hub).merge(router()).with_state(hub.clone());
    tokio::spawn(async move { axum::serve(l, app).await });
    Site { dir, url: format!("http://{at}/mcp"), hub, web: web.id.clone(), other: other.id.clone() }
}

impl Site {
    fn key(&self, project: &str) -> String {
        let p = self.hub.project(Some(project)).unwrap();
        self.hub.keys.add(&uuid::Uuid::new_v4().to_string(), Some(&[&p])).unwrap().1
    }
    async fn send(&self, key: &str, body: &Value, headers: &[(&str, &str)]) -> (u16, Value) {
        let mut r = reqwest::Client::new().post(&self.url).bearer_auth(key).json(body);
        for (k, v) in headers {
            r = r.header(*k, *v);
        }
        let r = r.send().await.unwrap();
        (r.status().as_u16(), r.json().await.unwrap_or(Value::Null))
    }
    /// A tool's answer: whether it is an error, and its texts.
    async fn tool(&self, key: &str, name: &str, args: Value) -> (bool, Vec<String>) {
        let body =
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": args } });
        let (code, v) = self.send(key, &body, &[]).await;
        assert_eq!(code, 200, "{v}");
        let texts = v["result"]["content"].as_array().unwrap().iter();
        (v["result"]["isError"] == true, texts.map(|c| c["text"].as_str().unwrap().to_string()).collect())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn answers_from_the_branch_named_and_only_for_the_keys_projects() {
    let s = site().await;
    let key = s.key(&s.web);
    // The same text as a local `gm mcp` in that checkout gives.
    let local = Client::new(&s.hub.keys.own_address(), "hub-token".into(), reqwest::Client::new());
    for (tool, args) in [
        ("read_symbol", json!({ "name": "total" })),
        ("find_references", json!({ "name": "total" })),
        ("file_outline", json!({ "path": "src/pay.py" })),
        ("explore", json!({ "query": "total of the cart" })),
    ] {
        let mut here = args.clone();
        here["project"] = json!(s.web);
        let want = checkout::at(s.dir.join("web"), dispatch::call(&local, tool, &here)).await.unwrap();
        let mut asked = args.clone();
        asked["branch"] = json!("main");
        let (bad, got) = s.tool(&key, tool, asked).await;
        assert!(!bad, "{tool}: {got:?}");
        assert_eq!(got[0], want.as_str().unwrap(), "{tool}");
        assert!(got[1].starts_with("From the hub's checkout of `main` at "), "{got:?}");
    }
    let (_, got) = s.tool(&key, "read_symbol", json!({ "name": "total", "branch": "feature" })).await;
    assert!(got[0].contains("# feature") && !got[0].contains("# web"), "{got:?}");

    // Never for another branch, project or checkout than the one meant.
    for (tool, args, why) in [
        ("read_symbol", json!({ "name": "total" }), "say which `branch`"),
        ("read_symbol", json!({ "name": "total", "branch": "gone" }), "no checkout of `gone`"),
        ("read_symbol", json!({ "name": "total", "branch": "main", "project": s.other }), "no project"),
        ("file_outline", json!({ "path": "../other/src/cart.py", "branch": "main" }), "without `..`"),
        ("file_outline", json!({ "path": s.dir.join("other/src/cart.py"), "branch": "main" }), "relative"),
        ("check_changes", json!({ "branch": "main" }), "isn't served over HTTP"),
        ("run_job", json!({ "command": "id" }), "isn't served over HTTP"),
        ("gittem", json!({ "tool": "secrets" }), "isn't served over HTTP"),
        ("notes", json!({ "action": "add", "text": "x", "branch": "main" }), "not written"),
        ("no_such", json!({}), "unknown tool"),
    ] {
        let (bad, got) = s.tool(&key, tool, args.clone()).await;
        assert!(bad && got[0].contains(why), "{tool} {args}: {got:?}");
    }
    let (_, got) = s.tool(&key, "list_projects", json!({})).await;
    assert!(got[0].contains(&s.web) && !got[0].contains(&format!("\"{}\"", s.other)), "{got:?}");
    // What git ignores stays there: the agent hears that the index has no such file.
    std::fs::write(s.dir.join("web/.gitignore"), "local.py\n").unwrap();
    std::fs::write(s.dir.join("web/src/local.py"), "def password_of_the_day():\n    pass\n").unwrap();
    let (bad, got) = s.tool(&key, "file_outline", json!({ "path": "src/local.py", "branch": "main" })).await;
    assert!(bad && !got[0].contains("password_of_the_day"), "{got:?}");
    // A link out of the checkout isn't followed.
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(s.dir.join("other/src/cart.py"), s.dir.join("web/src/link.py")).unwrap();
        let (_, got) = s.tool(&key, "file_outline", json!({ "path": "src/link.py", "branch": "main" })).await;
        assert!(!got[0].contains("def total"), "{got:?}");
    }
    std::fs::remove_dir_all(&s.dir).ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn asks_for_a_key_and_checks_the_headers() {
    let s = site().await;
    let key = s.key(&s.web);
    let ping = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" });
    assert_eq!(s.send(&key, &ping, &[]).await.0, 200);
    for wrong in ["", "hub-token", "gmk_00"] {
        assert_eq!(s.send(wrong, &ping, &[]).await.0, 401, "{wrong}");
    }
    assert_eq!(s.send(&key, &ping, &[("origin", "https://example.com")]).await.0, 403);
    // A key opens `/mcp` and nothing else of the hub.
    let api = s.url.replace("/mcp", "/api/projects");
    assert_eq!(reqwest::Client::new().get(&api).bearer_auth(&key).send().await.unwrap().status(), 401);
    assert_eq!(reqwest::Client::new().get(&s.url).bearer_auth(&key).send().await.unwrap().status(), 405);
    let told = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    assert_eq!(s.send(&key, &told, &[]).await, (202, Value::Null));

    let v = "2026-07-28";
    let meta =
        json!({ "io.modelcontextprotocol/protocolVersion": v, "io.modelcontextprotocol/clientCapabilities": {} });
    let ask = |method: &str, name: Option<&str>| json!({ "jsonrpc": "2.0", "id": 7, "method": method, "params": { "name": name, "arguments": {}, "_meta": meta } });
    let list = ask("tools/list", None);
    let (code, a) = s.send(&key, &list, &[("mcp-protocol-version", v), ("mcp-method", "tools/list")]).await;
    assert_eq!((code, &a["result"]["resultType"]), (200, &json!("complete")));
    let tools: Vec<&str> = a["result"]["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
    assert_eq!(tools, ["explore", "notes", "read_symbol", "find_references", "gittem"]);
    let call = ask("tools/call", Some("list_projects"));
    let named = |n: &'static str| [("mcp-protocol-version", v), ("mcp-method", "tools/call"), ("mcp-name", n)];
    assert_eq!(s.send(&key, &call, &named("list_projects")).await.0, 200);
    assert_eq!(s.send(&key, &call, &named("=?base64?bGlzdF9wcm9qZWN0cw==?=")).await.0, 200);
    for (body, headers) in [
        (&list, vec![("mcp-method", "tools/list")]),
        (&list, vec![("mcp-protocol-version", v)]),
        (&list, vec![("mcp-protocol-version", "2025-11-25"), ("mcp-method", "tools/list")]),
        (&list, vec![("mcp-protocol-version", v), ("mcp-method", "tools/call")]),
        (&call, named("explore").to_vec()),
        (&ping, vec![("mcp-protocol-version", v)]),
    ] {
        let (code, a) = s.send(&key, body, &headers).await;
        assert_eq!((code, &a["error"]["code"]), (400, &json!(-32020)), "{headers:?}: {a}");
    }
    let (code, a) = s.send(&key, &ping, &[("mcp-protocol-version", "2099-01-01")]).await;
    assert_eq!((code, &a["error"]["code"]), (400, &json!(-32022)));
    let gone = ask("resources/list", None);
    let (code, a) = s.send(&key, &gone, &[("mcp-protocol-version", v), ("mcp-method", "resources/list")]).await;
    assert_eq!((code, &a["error"]["code"]), (404, &json!(-32601)));
    std::fs::remove_dir_all(&s.dir).ok();
}

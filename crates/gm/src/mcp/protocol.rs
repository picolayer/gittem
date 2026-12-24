//! The revisions of the Model Context Protocol the server speaks.
//!
//! Up to 2025-11-25 a client opens with `initialize`, and both sides agree on a version. From
//! 2026-07-28 there is no handshake: every request says its version and the client's capabilities
//! in `_meta`, and is answered on its own. One process serves both.

use serde_json::{Value, json};

/// Those agreed on in `initialize`, newest first.
const HANDSHAKE: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
/// Those each request names itself.
const PER_REQUEST: &[&str] = &["2026-07-28"];

const VERSION: &str = "io.modelcontextprotocol/protocolVersion";
const CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";

pub(super) const INSTRUCTIONS: &str = "gittem: code intelligence over the hub's projects, and jobs on the user's machines. Find code with explore, read_symbol and find_references before grepping, and call check_changes before finishing. If gittem is wrong, unhelpful or lacks something, say so with its feedback tool. Other tools (worktrees, conflicts, CI watches, team, services) are one call away through the gittem tool. Tools answer for the hub project that holds your checkout; pass `project` for another repository.";

/// How a request is to be answered.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Era {
    Handshake,
    PerRequest,
}

/// Which way a request is made, or the error that answers it.
pub(super) fn era(req: &Value) -> Result<Era, Value> {
    let (method, meta) = (req["method"].as_str().unwrap_or(""), &req["params"]["_meta"]);
    if method == "initialize" || (meta.get(VERSION).is_none() && method != "server/discover") {
        return Ok(Era::Handshake);
    }
    let missing = |what: &str| json!({ "code": -32602, "message": format!("Invalid params: `_meta` has no `{what}`") });
    let asked = meta[VERSION].as_str().ok_or_else(|| missing(VERSION))?;
    if !PER_REQUEST.contains(&asked) {
        let data = json!({ "supported": supported(), "requested": asked });
        return Err(json!({ "code": -32022, "message": "Unsupported protocol version", "data": data }));
    }
    if !meta[CAPABILITIES].is_object() {
        return Err(missing(CAPABILITIES));
    }
    Ok(Era::PerRequest)
}

/// Over HTTP: whether the headers say what the body does. Anything between client and hub may
/// have decided by the headers alone.
pub(super) fn check_headers(era: Era, req: &Value, headers: &axum::http::HeaderMap) -> Result<(), Value> {
    let mismatch = |why: String| json!({ "code": -32020, "message": format!("Header mismatch: {why}") });
    let get = |name: &str| headers.get(name).map(|v| v.to_str().unwrap_or("\u{fffd}"));
    let version = get("mcp-protocol-version");
    if era == Era::Handshake {
        // Clients up to 2025-03-26 send no version, and `initialize` may come before one is agreed.
        return match version {
            Some(v) if PER_REQUEST.contains(&v) => {
                Err(mismatch(format!("MCP-Protocol-Version is '{v}', and the body's `_meta` has no version")))
            }
            Some(v) if req["method"] != "initialize" && !HANDSHAKE.contains(&v) => {
                let data = json!({ "supported": supported(), "requested": v });
                Err(json!({ "code": -32022, "message": "Unsupported protocol version", "data": data }))
            }
            _ => Ok(()),
        };
    }
    let same = |name: &str, sent: Option<String>, body: &str| match sent {
        None => Err(mismatch(format!("{name} is missing"))),
        Some(v) if v == body => Ok(()),
        Some(v) => Err(mismatch(format!("{name} header value '{v}' does not match body value '{body}'"))),
    };
    let params = &req["params"];
    same("MCP-Protocol-Version", version.map(String::from), params["_meta"][VERSION].as_str().unwrap_or(""))?;
    let method = req["method"].as_str().unwrap_or("");
    same("Mcp-Method", get("mcp-method").map(String::from), method)?;
    if method == "tools/call" {
        same("Mcp-Name", get("mcp-name").map(plain), params["name"].as_str().unwrap_or(""))?;
    }
    Ok(())
}

/// A header value, which is base64 between `=?base64?` and `?=` when it doesn't fit in ASCII.
fn plain(v: &str) -> String {
    use base64::Engine;
    let Some(b) = v.strip_prefix("=?base64?").and_then(|v| v.strip_suffix("?=")) else { return v.to_string() };
    let bytes = base64::engine::general_purpose::STANDARD.decode(b).ok();
    bytes.and_then(|b| String::from_utf8(b).ok()).unwrap_or_else(|| "\u{fffd}".into())
}

fn supported() -> Vec<&'static str> {
    PER_REQUEST.iter().chain(HANDSHAKE).copied().collect()
}

/// The answer to `initialize`: the version asked for when the server has it, else its newest.
pub(super) fn initialize(params: &Value, instructions: &str) -> Value {
    let asked = params["protocolVersion"].as_str().unwrap_or("");
    json!({
        "protocolVersion": HANDSHAKE.iter().find(|v| **v == asked).unwrap_or(&HANDSHAKE[0]),
        "capabilities": { "tools": {} },
        "serverInfo": server(),
        "instructions": instructions
    })
}

/// The answer to `server/discover`.
pub(super) fn discover(instructions: &str) -> Value {
    json!({
        "supportedVersions": supported(),
        "capabilities": { "tools": {} },
        "instructions": instructions,
        "ttlMs": 3_600_000,
        "cacheScope": "private"
    })
}

fn server() -> Value {
    json!({ "name": "gittem", "version": crate::VERSION })
}

/// The response to a request, as its revision has it.
pub(super) fn response(era: Era, id: &Value, result: Result<Value, Value>) -> Value {
    match result {
        Ok(mut r) => {
            if era == Era::PerRequest {
                r["resultType"] = json!("complete");
                r["_meta"]["io.modelcontextprotocol/serverInfo"] = server();
                // The tools change only when an extension is added or removed.
                if r["tools"].is_array() {
                    r["ttlMs"] = json!(300_000);
                    r["cacheScope"] = json!("private");
                }
            }
            json!({ "jsonrpc": "2.0", "id": id, "result": r })
        }
        Err(e) => json!({ "jsonrpc": "2.0", "id": id, "error": e }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_handshake_agrees_only_to_versions_the_server_has() {
        let agreed = |v: Value| initialize(&json!({ "protocolVersion": v }), "")["protocolVersion"].clone();
        for v in HANDSHAKE {
            assert_eq!(agreed(json!(v)), json!(v));
        }
        // The newest revision has no handshake to agree in.
        for v in [json!("banana"), json!("2026-07-28"), json!("2099-01-01"), json!(null)] {
            assert_eq!(agreed(v), json!("2025-11-25"));
        }
    }

    #[test]
    fn a_request_says_its_own_version() {
        let req = |method: &str, meta: Value| json!({ "id": 1, "method": method, "params": { "_meta": meta } });
        let meta = |v: &str| json!({ VERSION: v, CAPABILITIES: {} });
        assert_eq!(era(&req("tools/call", meta("2026-07-28"))), Ok(Era::PerRequest));
        assert_eq!(era(&req("tools/call", json!({ "progressToken": 1 }))), Ok(Era::Handshake));
        assert_eq!(era(&json!({ "id": 1, "method": "ping" })), Ok(Era::Handshake));
        let e = era(&req("tools/list", meta("1900-01-01"))).unwrap_err();
        assert_eq!((&e["code"], &e["data"]["requested"]), (&json!(-32022), &json!("1900-01-01")));
        assert_eq!(e["data"]["supported"][0], "2026-07-28");
        assert_eq!(era(&req("tools/list", json!({ VERSION: "2026-07-28" }))).unwrap_err()["code"], -32602);
        assert_eq!(era(&json!({ "id": 1, "method": "server/discover" })).unwrap_err()["code"], -32602);
    }

    #[test]
    fn a_result_is_complete_only_where_that_is_said() {
        let list = || Ok(json!({ "tools": [] }));
        let new = response(Era::PerRequest, &json!(1), list())["result"].clone();
        assert_eq!((&new["resultType"], &new["cacheScope"]), (&json!("complete"), &json!("private")));
        assert_eq!(new["_meta"]["io.modelcontextprotocol/serverInfo"]["name"], "gittem");
        assert_eq!(response(Era::Handshake, &json!(1), list())["result"], json!({ "tools": [] }));
    }
}

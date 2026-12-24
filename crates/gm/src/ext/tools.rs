//! What gm remembers about a version's tools, so listing them starts nothing, and the shape of
//! one: its name, and command-line flags from its JSON schema.

use serde_json::{Map, Value, json};

use anyhow::{Result, bail};

use super::Place;
use super::trust::{self, Usable};

/// Remember the tools a version had when it last started.
pub fn keep(u: &Usable, tools: &[Value]) {
    let f = u.dir.with_extension("tools.json");
    crate::files::save_private(&f, serde_json::to_vec(tools).unwrap_or_default());
}

/// The tools remembered for a version. None: it never started.
pub fn known(u: &Usable) -> Option<Vec<Value>> {
    serde_json::from_slice(&std::fs::read(u.dir.with_extension("tools.json")).ok()?).ok()
}

/// A tool an agent can call, as its extension describes it.
#[derive(Clone, Debug)]
pub struct Offered {
    pub id: String,
    pub tool: Value,
    /// Whether the manifest wants it among the agent's own tools.
    pub listed: bool,
    pub approval: bool,
}

/// The tools of every extension that may run here. Starts nothing: one whose tools aren't known
/// yet is left out.
pub fn offered(place: &Place) -> Vec<Offered> {
    // Nothing was ever trusted in most repositories: say so without asking git anything.
    if !place.dir.join("trust.json").exists() {
        return Vec::new();
    }
    let all = trust::all(place).unwrap_or_default();
    let usable = all.iter().filter_map(|f| f.usable(place).ok());
    let mut out = Vec::new();
    for u in usable {
        for tool in known(&u).unwrap_or_default() {
            let approval = tool["name"].as_str().is_some_and(|n| u.manifest.agent.approval.contains_key(n));
            out.push(Offered { id: u.id.clone(), tool, listed: u.manifest.surfaces.mcp_tools, approval });
        }
    }
    out
}

pub fn find<'a>(u: &Usable, tools: &'a [Value], name: &str) -> Result<&'a Value> {
    if let Some(t) = tools.iter().find(|t| t["name"] == name) {
        return Ok(t);
    }
    let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    bail!("{} has no tool `{name}`; it has {}", u.id, names.join(", "))
}

/// `--dry-run`, `dry_run` and `dryRun` are the same name.
fn plain(s: &str) -> String {
    s.chars().filter(|c| *c != '-' && *c != '_').flat_map(char::to_lowercase).collect()
}

/// What a property takes when it's given. The Python SDK writes an optional argument as
/// `anyOf` its type and `null`, without a `type` of its own.
fn when_set(schema: &Value) -> &Value {
    if !schema["type"].is_null() || schema["enum"].is_array() {
        return schema;
    }
    let of = ["anyOf", "oneOf"].iter().find_map(|k| schema[*k].as_array());
    let mut some = of.into_iter().flatten().filter(|s| s["type"] != "null");
    match (some.next(), some.next()) {
        (Some(one), None) => one,
        _ => schema,
    }
}

/// A property's type; `["string", "null"]` counts as `string`.
fn kind(schema: &Value) -> &str {
    let schema = when_set(schema);
    match &schema["type"] {
        Value::String(s) => s,
        Value::Array(a) => a.iter().filter_map(Value::as_str).find(|t| *t != "null").unwrap_or("string"),
        _ if schema["enum"].is_array() => "string",
        _ => "any",
    }
}

fn flag(name: &str) -> String {
    let mut s = String::new();
    for c in name.chars() {
        if c.is_uppercase() && !s.is_empty() {
            s.push('-');
        }
        s.extend(c.to_lowercase().map(|c| if c == '_' { '-' } else { c }));
    }
    s
}

fn value(name: &str, schema: &Value, text: &str) -> Result<Value> {
    let schema = when_set(schema);
    let v = match kind(schema) {
        "string" => json!(text),
        "integer" => match text.parse::<i64>() {
            Ok(n) => json!(n),
            Err(_) => bail!("--{} takes a whole number, not `{text}`", flag(name)),
        },
        "number" => match text.parse::<f64>() {
            Ok(n) if n.is_finite() => json!(n),
            _ => bail!("--{} takes a number, not `{text}`", flag(name)),
        },
        "boolean" => match text {
            "true" => json!(true),
            "false" => json!(false),
            _ => bail!("--{} takes true or false, not `{text}`", flag(name)),
        },
        "object" => match serde_json::from_str::<Value>(text) {
            Ok(v) if v.is_object() => v,
            _ => bail!("--{} takes a JSON object, not `{text}`", flag(name)),
        },
        _ => serde_json::from_str(text).unwrap_or_else(|_| json!(text)),
    };
    if let Some(of) = schema["enum"].as_array().filter(|of| !of.contains(&v)) {
        let of: Vec<String> = of.iter().map(|x| x.as_str().map_or_else(|| x.to_string(), str::to_string)).collect();
        bail!("--{} is one of {}, not `{text}`", flag(name), of.join(", "));
    }
    Ok(v)
}

/// Arguments for a tool from the command line: flags by its schema, or one JSON object.
pub fn arguments(tool: &Value, args: &[String]) -> Result<Value> {
    if let [one] = args
        && one.trim_start().starts_with('{')
    {
        return Ok(serde_json::from_str(one)?);
    }
    let schema = &tool["inputSchema"];
    let none = Map::new();
    let props = schema["properties"].as_object().unwrap_or(&none);
    let mut out = Map::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let Some(given) = a.strip_prefix("--").filter(|g| !g.is_empty()) else {
            bail!("`{a}`: give arguments as flags.\n{}", usage(tool));
        };
        let (name, inline) = given.split_once('=').map_or((given, None), |(n, v)| (n, Some(v.to_string())));
        let find = |n: &str| props.iter().find(|(p, _)| p.as_str() == n || plain(p) == plain(n));
        let (key, p, off) = match (find(name), name.strip_prefix("no-").and_then(find)) {
            (Some((k, p)), _) => (k, p, false),
            (None, Some((k, p))) if kind(p) == "boolean" && inline.is_none() => (k, p, true),
            _ => bail!("no flag --{name}.\n{}", usage(tool)),
        };
        if kind(p) == "boolean" && inline.is_none() {
            out.insert(key.clone(), json!(!off));
            continue;
        }
        let Some(text) = inline.or_else(|| it.next().cloned()) else { bail!("--{name} needs a value") };
        if kind(p) == "array" {
            // Repeat the flag for more, or give them all as JSON.
            let list = out.entry(key.clone()).or_insert_with(|| json!([])).as_array_mut().expect("made above");
            match serde_json::from_str::<Value>(&text) {
                Ok(Value::Array(all)) => list.extend(all),
                _ => list.push(value(key, &when_set(p)["items"], &text)?),
            }
        } else {
            out.insert(key.clone(), value(key, p, &text)?);
        }
    }
    let required = schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str);
    let missing: Vec<String> = required.filter(|r| !out.contains_key(*r)).map(|r| format!("--{}", flag(r))).collect();
    if !missing.is_empty() {
        bail!("missing {}.\n{}", missing.join(", "), usage(tool));
    }
    Ok(Value::Object(out))
}

/// The tool's flags, from its schema.
pub fn usage(tool: &Value) -> String {
    let schema = &tool["inputSchema"];
    let mut s = format!("{}: {}\n", tool["name"].as_str().unwrap_or(""), tool["description"].as_str().unwrap_or(""));
    let required: Vec<&str> = schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    for (name, p) in schema["properties"].as_object().into_iter().flatten() {
        let takes = match (kind(p), when_set(p)["enum"].as_array()) {
            ("boolean", _) => String::new(),
            (_, Some(of)) => {
                let of: Vec<&str> = of.iter().filter_map(Value::as_str).collect();
                format!(" <{}>", of.join("|"))
            }
            (k, None) => format!(" <{k}>"),
        };
        let left = format!("--{}{takes}", flag(name));
        let must = if required.contains(&name.as_str()) { " (required)" } else { "" };
        s.push_str(&format!("  {left:<28} {}{must}\n", p["description"].as_str().unwrap_or("")));
    }
    s.trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool() -> Value {
        json!({ "name": "deploy", "description": "Deploy a service.", "inputSchema": {
            "type": "object",
            "properties": {
                "service": { "type": "string", "description": "Which one" },
                "env": { "type": "string", "enum": ["staging", "production"] },
                "dryRun": { "type": "boolean" },
                "max_wait": { "type": ["integer", "null"] },
                "tags": { "type": "array", "items": { "type": "string" } },
                "labels": { "type": "object" }
            },
            "required": ["service"]
        } })
    }

    fn args(a: &[&str]) -> Result<Value> {
        arguments(&tool(), &a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn flags_come_from_the_schema() {
        let v = args(&[
            "--service",
            "api",
            "--dry-run",
            "--max-wait=5",
            "--tags",
            "a",
            "--tags",
            "b",
            "--labels",
            "{\"x\":1}",
            "--env",
            "staging",
        ]);
        let want = json!({ "service": "api", "dryRun": true, "max_wait": 5, "tags": ["a", "b"], "labels": { "x": 1 }, "env": "staging" });
        assert_eq!(v.unwrap(), want);
        assert_eq!(args(&["--service=api", "--no-dry-run"]).unwrap()["dryRun"], false);
        assert_eq!(args(&["{\"service\": \"api\"}"]).unwrap(), json!({ "service": "api" }));
        // Text stays text, also when it reads as a number.
        assert_eq!(args(&["--service", "42"]).unwrap()["service"], "42");
    }

    /// `find(isbn: str | None = None, …)` as the Python MCP SDK describes it.
    #[test]
    fn optional_arguments_of_the_python_sdk_keep_their_types() {
        let or_null =
            |t: Value, title: &str| json!({ "anyOf": [t, { "type": "null" }], "default": null, "title": title });
        let tool = json!({ "name": "find", "description": "Find books.", "inputSchema": {
            "properties": {
                "isbn": or_null(json!({ "type": "string" }), "Isbn"),
                "in_stock": or_null(json!({ "type": "boolean" }), "In Stock"),
                "tags": or_null(json!({ "items": { "type": "string" }, "type": "array" }), "Tags"),
                "format": or_null(json!({ "enum": ["paper", "audio"], "type": "string" }), "Format"),
                "shelf": { "anyOf": [{ "type": "integer" }, { "type": "string" }, { "type": "null" }], "default": null }
            },
            "title": "findArguments",
            "type": "object"
        } });
        let args = |a: &str| arguments(&tool, &a.split(' ').map(String::from).collect::<Vec<_>>());
        assert_eq!(
            args("--isbn 9780441013593 --in-stock --tags 1 --tags new --shelf 4").unwrap(),
            json!({ "isbn": "9780441013593", "in_stock": true, "tags": ["1", "new"], "shelf": 4 })
        );
        assert_eq!(args("--no-in-stock").unwrap(), json!({ "in_stock": false }));
        assert!(args("--format video").unwrap_err().to_string().contains("paper, audio"));
        let u = usage(&tool);
        assert!(
            ["--isbn <string>", "--in-stock ", "--tags <array>", "--format <paper|audio>", "--shelf <any>"]
                .iter()
                .all(|f| u.contains(f)),
            "{u}"
        );
    }

    #[test]
    fn a_wrong_flag_says_what_there_is() {
        let e = |a: &[&str]| args(a).unwrap_err().to_string();
        assert!(e(&[]).contains("missing --service"));
        assert!(e(&["--service", "x", "--env", "prod"]).contains("staging, production"));
        assert!(e(&["--service", "x", "--max-wait", "soon"]).contains("whole number"));
        let u = e(&["--servce", "x"]);
        assert!(u.contains("no flag --servce") && u.contains("--dry-run") && u.contains("(required)"), "{u}");
    }
}

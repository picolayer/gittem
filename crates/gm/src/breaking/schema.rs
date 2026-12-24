//! Two versions of a JSON Schema, compared for one side at a time. What an API sends may narrow
//! and what it accepts may widen; the other way round, somebody breaks. The `$ref`s are followed
//! and each pair of named schemas is compared once, however many operations use it.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

use serde_json::Value;

use super::{Level, Side};

/// Schemas inside schemas, and references to references, past which a comparison stops.
const DEEP: usize = 24;
/// Pairs of named schemas compared for one file.
const MAX_PAIRS: usize = 20_000;

/// A document `$ref`s point into.
pub struct Doc {
    pub root: Value,
}

impl Doc {
    /// What `v` refers to in the end, with the name of the last reference; `None` for a reference
    /// into another file, or to nothing.
    pub fn follow<'a>(&'a self, mut v: &'a Value) -> Option<(&'a Value, Option<&'a str>)> {
        let mut name = None;
        for _ in 0..DEEP {
            let Some(r) = v.get("$ref").and_then(Value::as_str) else { return Some((v, name)) };
            v = self.root.pointer(r.strip_prefix('#')?)?;
            name = Some(r);
        }
        None
    }
}

fn short(reference: &str) -> String {
    reference.rsplit('/').next().unwrap_or(reference).replace("~1", "/").replace("~0", "~")
}

/// A schema with its `allOf` and its one-of-something-or-null folded in.
#[derive(Default, Clone)]
struct Shape<'a> {
    types: BTreeSet<&'a str>,
    nullable: bool,
    format: Option<&'a str>,
    values: Option<BTreeSet<String>>,
    props: BTreeMap<&'a str, &'a Value>,
    required: BTreeSet<&'a str>,
    closed: bool,
    extra: Option<&'a Value>,
    items: Option<&'a Value>,
    variants: Vec<&'a Value>,
    limits: BTreeMap<&'static str, f64>,
    /// Something here can't be read: a reference to another file.
    opaque: bool,
}

const UPPER: [&str; 3] = ["maxLength", "maximum", "maxItems"];
const LOWER: [&str; 3] = ["minLength", "minimum", "minItems"];

fn is_null(v: &Value) -> bool {
    v.get("type").and_then(Value::as_str) == Some("null")
        || v.get("enum").and_then(Value::as_array).is_some_and(|e| e.len() == 1 && e[0].is_null())
}

fn flag(v: &Value, key: &str) -> bool {
    v.get(key).and_then(Value::as_bool) == Some(true)
}

fn fold<'a>(doc: &'a Doc, v: &'a Value, s: &mut Shape<'a>, depth: usize) {
    if depth > DEEP {
        s.opaque = true;
        return;
    }
    let Some((v, _)) = doc.follow(v) else {
        s.opaque = true;
        return;
    };
    match v.get("type") {
        Some(Value::String(t)) => {
            s.types.insert(t);
        }
        Some(Value::Array(ts)) => s.types.extend(ts.iter().filter_map(Value::as_str)),
        _ => {}
    }
    if s.types.remove("null") || flag(v, "nullable") || flag(v, "x-nullable") {
        s.nullable = true;
    }
    if let Some(f) = v.get("format").and_then(Value::as_str) {
        s.format = Some(f);
    }
    let one = v.get("const").map(std::slice::from_ref);
    if let Some(e) = v.get("enum").and_then(Value::as_array).map(Vec::as_slice).or(one) {
        s.nullable |= e.iter().any(Value::is_null);
        s.values = Some(
            e.iter().filter(|x| !x.is_null()).map(|x| x.as_str().map_or_else(|| x.to_string(), String::from)).collect(),
        );
    }
    if let Some(p) = v.get("properties").and_then(Value::as_object) {
        s.props.extend(p.iter().map(|(k, x)| (k.as_str(), x)));
    }
    if let Some(r) = v.get("required").and_then(Value::as_array) {
        s.required.extend(r.iter().filter_map(Value::as_str));
    }
    match v.get("additionalProperties") {
        Some(Value::Bool(false)) => s.closed = true,
        Some(x @ Value::Object(o)) if !o.is_empty() => s.extra = Some(x),
        _ => {}
    }
    if let Some(i) = v.get("items").filter(|i| i.is_object()) {
        s.items = Some(i);
    }
    for k in UPPER.iter().chain(&LOWER) {
        if let Some(n) = v.get(*k).and_then(Value::as_f64) {
            s.limits.insert(k, n);
        }
    }
    for part in v.get("allOf").and_then(Value::as_array).into_iter().flatten() {
        fold(doc, part, s, depth + 1);
    }
    for k in ["oneOf", "anyOf"] {
        let Some(all) = v.get(k).and_then(Value::as_array) else { continue };
        let real: Vec<&Value> = all.iter().filter(|x| !is_null(x)).collect();
        s.nullable |= real.len() < all.len();
        match real.as_slice() {
            [only] => fold(doc, only, s, depth + 1),
            _ => s.variants.extend(real),
        }
    }
    if s.types.is_empty() && s.variants.is_empty() {
        if !s.props.is_empty() || s.extra.is_some() {
            s.types.insert("object");
        } else if s.items.is_some() {
            s.types.insert("array");
        }
    }
}

fn shape<'a>(doc: &'a Doc, v: &'a Value) -> Shape<'a> {
    let mut s = Shape::default();
    fold(doc, v, &mut s, 0);
    s
}

/// A difference, before it's known which operations it reaches.
pub struct Found {
    pub name: String,
    pub what: String,
    pub level: Level,
    pub side: Side,
    pub fix: String,
    /// The named schema it's in, and the property: what a user of it writes.
    pub owner: Option<String>,
    pub field: Option<String>,
    /// A field writers must now send.
    pub demanded: bool,
    /// Writers could send any value, and now there's a limit or a list of values.
    pub first: bool,
    node: usize,
}

struct Node<'a> {
    label: String,
    owner: Option<String>,
    parents: Vec<usize>,
    /// The operation it stands for.
    root: Option<String>,
    todo: Option<(&'a Value, &'a Value, Side)>,
}

pub struct Compare<'a> {
    old: &'a Doc,
    new: &'a Doc,
    nodes: Vec<Node<'a>>,
    by_ref: HashMap<(&'a str, &'a str, Side), usize>,
    queue: VecDeque<usize>,
    found: Vec<Found>,
}

/// Where in the schemas a comparison is.
#[derive(Clone)]
struct At {
    node: usize,
    label: String,
    field: Option<String>,
    depth: usize,
}

impl At {
    fn into(&self, prop: &str) -> At {
        At {
            label: if self.label.is_empty() { prop.to_string() } else { format!("{}.{prop}", self.label) },
            field: Some(prop.to_string()),
            depth: self.depth + 1,
            ..*self
        }
    }
    fn inside(&self, mark: &str) -> At {
        At { label: format!("{}{mark}", self.label), field: self.field.clone(), depth: self.depth + 1, ..*self }
    }
}

fn types(s: &BTreeSet<&str>) -> String {
    s.iter().copied().collect::<Vec<_>>().join(" or ")
}

/// Every type of `a` is one of `b`'s; an integer is a number.
fn within(a: &BTreeSet<&str>, b: &BTreeSet<&str>) -> bool {
    a.iter().all(|t| b.contains(t) || *t == "integer" && b.contains("number"))
}

/// Whether a limit where there was none refuses values that `x` took: not `minLength: 0`, not the
/// ends of a number's own range, and not what the old list of values or format settled already.
fn first_limit(x: &Shape, k: &str, n: f64) -> bool {
    const INT32: f64 = 2_147_483_647.0;
    // The largest whole number every JSON reader keeps.
    const SAFE: f64 = 9_007_199_254_740_991.0;
    let number = x.types.contains("integer") || x.types.contains("number");
    let end = if x.format == Some("int32") { INT32 } else { SAFE };
    x.values.is_none()
        && match k {
            "minLength" => x.types.contains("string") && x.format.is_none() && n > 0.0,
            "maxLength" => x.types.contains("string") && x.format.is_none(),
            "minItems" => x.types.contains("array") && n > 0.0,
            "maxItems" => x.types.contains("array"),
            "minimum" => number && n > -end,
            _ => number && n < end,
        }
}

fn quoted(values: &[&String]) -> String {
    let shown: Vec<String> = values.iter().take(4).map(|v| format!("`{v}`")).collect();
    let more = if values.len() > 4 { format!(" and {} more", values.len() - 4) } else { String::new() };
    format!("{}{more}", shown.join(", "))
}

impl<'a> Compare<'a> {
    pub fn new(old: &'a Doc, new: &'a Doc) -> Compare<'a> {
        Compare { old, new, nodes: vec![], by_ref: HashMap::new(), queue: VecDeque::new(), found: vec![] }
    }

    /// Compare two schemas an operation uses. `root` names the operation, `label` the place in it
    /// (empty at the top of a schema file).
    pub fn add(&mut self, root: &str, label: &str, a: &'a Value, b: &'a Value, side: Side) {
        let node = self.nodes.len();
        self.nodes.push(Node {
            label: label.to_string(),
            owner: None,
            parents: vec![],
            root: Some(root.to_string()),
            todo: None,
        });
        self.schemas(&At { node, label: label.to_string(), field: None, depth: 0 }, a, b, side);
    }

    /// What was found, each with the operations it reaches.
    pub fn finish(mut self) -> Vec<(Found, Vec<String>)> {
        while let Some(n) = self.queue.pop_front() {
            if let Some((a, b, side)) = self.nodes[n].todo.take() {
                let at = At { node: n, label: self.nodes[n].label.clone(), field: None, depth: 0 };
                self.shapes(&at, a, b, side);
            }
        }
        let mut reach: HashMap<usize, Vec<String>> = HashMap::new();
        let nodes = &self.nodes;
        self.found
            .into_iter()
            .map(|f| {
                let roots = reach.entry(f.node).or_insert_with(|| {
                    let (mut seen, mut left, mut out) = (BTreeSet::from([f.node]), vec![f.node], BTreeSet::new());
                    while let Some(n) = left.pop() {
                        out.extend(nodes[n].root.clone());
                        left.extend(nodes[n].parents.iter().copied().filter(|p| seen.insert(*p)));
                    }
                    out.into_iter().filter(|r| !r.is_empty()).collect()
                });
                (f, roots.clone())
            })
            .collect()
    }

    fn say(&mut self, at: &At, level: Level, side: Side, what: String, fix: &str) {
        self.found.push(Found {
            name: at.label.clone(),
            what,
            level,
            side,
            fix: fix.to_string(),
            owner: self.nodes[at.node].owner.clone(),
            field: at.field.clone(),
            demanded: false,
            first: false,
            node: at.node,
        });
    }

    fn schemas(&mut self, at: &At, a: &'a Value, b: &'a Value, side: Side) {
        if at.depth > DEEP {
            return;
        }
        let of = |v: &'a Value| v.get("$ref").and_then(Value::as_str).filter(|r| r.starts_with('#'));
        let (Some(ra), Some(rb)) = (of(a), of(b)) else { return self.shapes(at, a, b, side) };
        let next = self.nodes.len();
        match self.by_ref.entry((ra, rb, side)) {
            std::collections::hash_map::Entry::Occupied(e) => {
                let n = *e.get();
                self.nodes[n].parents.push(at.node);
            }
            std::collections::hash_map::Entry::Vacant(e) if next < MAX_PAIRS => {
                e.insert(next);
                let name = short(ra);
                self.nodes.push(Node {
                    label: name.clone(),
                    owner: Some(name),
                    parents: vec![at.node],
                    root: None,
                    todo: Some((a, b, side)),
                });
                self.queue.push_back(next);
            }
            std::collections::hash_map::Entry::Vacant(_) => {}
        }
    }

    fn shapes(&mut self, at: &At, a: &'a Value, b: &'a Value, side: Side) {
        let (x, y) = (shape(self.old, a), shape(self.new, b));
        if x.opaque || y.opaque {
            return;
        }
        let reads = side == Side::Readers;
        if !x.variants.is_empty() || !y.variants.is_empty() {
            return self.variants(at, &x, &y, side);
        }
        if !x.types.is_empty() && !y.types.is_empty() && x.types != y.types {
            let fine = if reads { within(&y.types, &x.types) } else { within(&x.types, &y.types) };
            if !fine {
                let what = format!("type changed from {} to {}", types(&x.types), types(&y.types));
                return self.say(at, Level::Breaking, side, what, "keep the type, and add a new field for the new one");
            }
        } else if x.types.is_empty() != y.types.is_empty() {
            // Said more or said less: whether the values changed too, the file doesn't tell.
            let narrowed = x.types.is_empty();
            if narrowed != reads {
                let what = if narrowed {
                    format!("had no type and is now {}", types(&y.types))
                } else {
                    format!("was {} and now has no type", types(&x.types))
                };
                self.say(at, Level::Unclear, side, what, "check that the values are still the same");
            }
            return;
        }
        if x.types.is_empty() {
            return;
        }
        if x.nullable != y.nullable && y.nullable == reads {
            let what = if reads { "can now be null" } else { "no longer accepts null" };
            let fix = if reads { "keep sending a value" } else { "keep accepting null" };
            self.say(at, Level::Breaking, side, what.into(), fix);
        }
        if let (Some(f), Some(g)) = (x.format, y.format)
            && f != g
        {
            let what = format!("format changed from {f} to {g}");
            self.say(at, Level::Unclear, side, what, "check that both read each other's values");
        }
        self.values(at, &x, &y, side);
        for (k, n) in &y.limits {
            let Some(o) = x.limits.get(k) else {
                if !reads && first_limit(&x, k, *n) {
                    let what = format!("`{k}` is now {n} and had no limit, so values accepted before are refused");
                    self.say(at, Level::Breaking, side, what, "keep accepting what was valid");
                    self.found.last_mut().expect("just said").first = true;
                }
                continue;
            };
            if !reads && if UPPER.contains(k) { n < o } else { n > o } {
                let what = format!("`{k}` went from {o} to {n}, so values accepted before are refused");
                self.say(at, Level::Breaking, side, what, "keep accepting what was valid");
            }
        }
        self.properties(at, &x, &y, side);
        if let (Some(i), Some(j)) = (x.items, y.items) {
            self.schemas(&at.inside("[]"), i, j, side);
        }
        if let (Some(i), Some(j)) = (x.extra, y.extra) {
            self.schemas(&at.inside("{}"), i, j, side);
        }
    }

    fn values(&mut self, at: &At, x: &Shape, y: &Shape, side: Side) {
        if let (None, Some(w)) = (&x.values, &y.values)
            && side == Side::Writers
            && !(x.types.contains("boolean") && w.len() > 1)
        {
            let what = format!("took any value and now accepts only {}", quoted(&w.iter().collect::<Vec<_>>()));
            self.say(at, Level::Breaking, side, what, "keep accepting the other values");
            self.found.last_mut().expect("just said").first = true;
        }
        let (Some(v), Some(w)) = (&x.values, &y.values) else { return };
        let gone: Vec<&String> = v.difference(w).collect();
        let new: Vec<&String> = w.difference(v).collect();
        if side == Side::Writers && !gone.is_empty() {
            let what = format!("no longer accepts {}", quoted(&gone));
            self.say(at, Level::Breaking, side, what, "keep accepting the old value and map it to the new one");
        }
        if side == Side::Readers && !new.is_empty() {
            let what = format!("can now be {}", quoted(&new));
            self.say(at, Level::Unclear, side, what, "check that readers accept a value they don't know");
        }
    }

    fn properties(&mut self, at: &At, x: &Shape<'a>, y: &Shape<'a>, side: Side) {
        let reads = side == Side::Readers;
        // Not part of this side's data.
        let other = if reads { "writeOnly" } else { "readOnly" };
        let hidden = |doc: &Doc, v: &Value| flag(v, other) || doc.follow(v).is_some_and(|(v, _)| flag(v, other));
        for (name, was) in &x.props {
            let here = at.into(name);
            if hidden(self.old, was) {
                continue;
            }
            let Some(now) = y.props.get(name) else {
                // The one new property that is the same: it was renamed.
                let same: Vec<&str> =
                    y.props.iter().filter(|(n, v)| !x.props.contains_key(*n) && *v == was).map(|(n, _)| *n).collect();
                let renamed = if let [n] = same.as_slice() { format!(" (now `{n}`?)") } else { String::new() };
                if reads {
                    let fix = format!("keep sending `{name}` next to what replaces it until its readers have moved");
                    self.say(&here, Level::Breaking, side, format!("removed from what is sent{renamed}"), &fix);
                } else if y.closed {
                    let fix = format!("keep accepting `{name}`");
                    let what = format!("no longer accepted, and unknown fields are refused{renamed}");
                    self.say(&here, Level::Breaking, side, what, &fix);
                } else {
                    let what = format!("no longer read: what is sent in it may be ignored{renamed}");
                    self.say(&here, Level::Unclear, side, what, "check that nobody relies on it");
                }
                continue;
            };
            if hidden(self.new, now) {
                continue;
            }
            match (x.required.contains(name), y.required.contains(name)) {
                (true, false) if reads => {
                    let what = "was always sent and can now be missing".to_string();
                    self.say(&here, Level::Breaking, side, what, "keep sending it every time");
                }
                (false, true) if !reads => self.demanded(&here, now, "is now required"),
                _ => {}
            }
            self.schemas(&here, was, now, side);
        }
        if !reads {
            for (name, now) in y.props.iter().filter(|(n, _)| !x.props.contains_key(*n) && y.required.contains(*n)) {
                if !hidden(self.new, now) {
                    self.demanded(&at.into(name), now, "is new and required");
                }
            }
        }
    }

    /// A field writers must now send.
    fn demanded(&mut self, at: &At, v: &Value, what: &str) {
        let default = v.get("default").or_else(|| self.new.follow(v).and_then(|(v, _)| v.get("default")));
        if default.is_some_and(|d| !d.is_null()) {
            let what = format!("{what}, and has a default");
            return self.say(
                at,
                Level::Unclear,
                Side::Writers,
                what,
                "leave it out of `required`: the default fills it in",
            );
        }
        self.say(at, Level::Breaking, Side::Writers, what.to_string(), "make it optional, or give it a default");
        self.found.last_mut().expect("just said").demanded = true;
    }

    fn variants(&mut self, at: &At, x: &Shape<'a>, y: &Shape<'a>, side: Side) {
        if x.variants.is_empty() != y.variants.is_empty() {
            let what = if x.variants.is_empty() {
                "is now one of several shapes"
            } else {
                "is no longer one of several shapes"
            };
            return self.say(at, Level::Unclear, side, what.into(), "check that both sides still read each other");
        }
        let name = |v: &'a Value| {
            v.get("$ref").and_then(Value::as_str).map(short).or_else(|| v.get("title")?.as_str().map(String::from))
        };
        let mut left: Vec<&'a Value> = y.variants.clone();
        let mut gone = Vec::new();
        for v in &x.variants {
            let same = left.iter().position(|w| w == v || name(v).is_some() && name(w) == name(v));
            match same {
                Some(i) => {
                    let w = left.remove(i);
                    self.schemas(&at.inside(""), v, w, side);
                }
                None => gone.push(*v),
            }
        }
        if gone.is_empty() && left.is_empty() {
            return;
        }
        let names = |vs: &[&'a Value]| vs.iter().map(|v| name(v)).collect::<Option<Vec<_>>>();
        match (names(&gone), names(&left)) {
            (Some(g), Some(l)) => {
                if side == Side::Writers && !g.is_empty() && l.is_empty() {
                    let what = format!("no longer accepts {}", quoted(&g.iter().collect::<Vec<_>>()));
                    self.say(at, Level::Breaking, side, what, "keep accepting the old shape");
                } else if side == Side::Readers && !l.is_empty() || !g.is_empty() && !l.is_empty() {
                    let what = format!("can now be {}", quoted(&l.iter().collect::<Vec<_>>()));
                    self.say(at, Level::Unclear, side, what, "check that both sides still read each other");
                }
            }
            _ => self.say(
                at,
                Level::Unclear,
                side,
                "the shapes it can have changed".into(),
                "check that both sides still read each other",
            ),
        }
    }
}

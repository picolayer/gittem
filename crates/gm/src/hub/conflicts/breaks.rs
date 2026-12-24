//! Work that breaks other work at merge (AS13): one piece removes or renames a definition that
//! another starts using. Each diff's removed lines are read for what they define and its added
//! lines for the names they use, so a pull request that starts calling `parse_v1` while another
//! deletes it is flagged before either merges. The same names answer "who else uses this" for a
//! checkout: other worktrees, open pull requests, and the target branch since it branched.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, LazyLock};

use regex::Regex;
use serde::Serialize;

use super::{ConflictReport, Diff};
use crate::git;

/// Names kept per piece of work: enough for a real change, bounded for a generated one.
const MAX_NAMES: usize = 8_000;

/// A function, class or type defined on a line, at any depth, after any modifiers: `pub const fn`,
/// `unsafe extern "C" fn`, `export abstract class`, `public sealed record`.
static DEF: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"^\s*(?:(?:export|default|declare|pub(?:\([^)]*\))?|public|private|protected|internal|static|sealed|abstract|partial|override|virtual|async|unsafe|const|final|extern(?:\s+"[^"]*")?)\s+)*(?:def|fn|class|struct|enum|trait|interface|record|function|func(?:\s*\([^)]*\))?)\s+([A-Za-z_][A-Za-z0-9_]*)"#,
    )
    .unwrap()
});
/// A method declared with an access modifier and a return type, as C# and Java write it:
/// `public async Task<Item> GetItem(`. A constructor has no return type, so it isn't one.
static METHOD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^\s*(?:public|private|protected|internal)\s+(?:(?:static|virtual|override|abstract|sealed|async|extern|unsafe|new|partial|readonly|final|synchronized)\s+)*(?:[A-Za-z_][\w.]*(?:<[^()=;]*?>)?|\([^()]*\))(?:\[\])*\??\s+([A-Za-z_]\w*)\s*(?:<[^()=;]*>)?\s*\(",
    )
    .unwrap()
});
/// A constant at the top level, named in capitals: `DEFAULT_TIMEOUT = 30` (Python, Makefiles,
/// env files).
static CONST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([A-Z][A-Z0-9_]*[A-Z0-9])\s*(?::[^=]*)?=[^=]").unwrap());
/// A constant, variable or type alias defined at the top level of a file.
static TOP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:export\s+)?(?:pub(?:\([^)]*\))?\s+)?(?:const|let|var|type|static)\s+([A-Za-z_][A-Za-z0-9_]*)")
        .unwrap()
});
/// A type alias below the top level: in a namespace, a `declare module`, a Rust `impl`.
static NESTED_TYPE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s+(?:export\s+)?(?:declare\s+)?type\s+([A-Za-z_][A-Za-z0-9_]*)\s*(?:<[^>]*>)?\s*=").unwrap()
});
/// A Rust macro: `macro_rules! name {`.
static MACRO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*macro_rules!\s*([A-Za-z_][A-Za-z0-9_]*)").unwrap());
/// Python: a variable at the top of a module, which other modules import by name.
static PY_VAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([a-z_][a-z0-9_]*)\s*(?::[^=]*)?=[^=]").unwrap());
/// Go: a name one tab in, as `const (`, `var (` and `type (` blocks declare them:
/// `\tmaxEntries = 100`, `\tTimeout time.Duration = 5`, `\tlexer struct {`, `\tSet[T any] struct {`. In a function body
/// the first shape assigns, which only counts when the name is a definition the project has once.
static GO_BLOCK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^\t([A-Za-z_][A-Za-z0-9_]*)(?:(?:\s+[\w.*\[\]]+)?\s*=[^=]|(?:\[[^\]]*\])?\s+(?:struct|interface)\s*\{)",
    )
    .unwrap()
});
/// Go: a constant continued in a `const (` block without a value, as after an `iota`:
/// `\tCategoryMarkup`. Read only inside such a block: elsewhere the same line embeds a type.
static GO_CONST_NEXT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\t([A-Za-z_][A-Za-z0-9_]*)\s*(?://.*)?$").unwrap());
/// C#: a property, `public string Name { get; set; }` or `int Count => items.Count;`.
static CS_PROPERTY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^\s*(?:(?:public|private|protected|internal|static|virtual|override|abstract|sealed|new|readonly|required)\s+)*[A-Za-z_][\w.]*(?:<[^()=;]*?>)?(?:\[\])*\??\s+([A-Za-z_]\w*)\s*(?:\{\s*(?:get|set|init)\b|=>)",
    )
    .unwrap()
});
/// C#: a member of an interface, which takes no access modifier: `    Task<Item> GetItem(Guid id);`.
/// The type is capitalised or a built-in one, so `return Load(x);` isn't one.
static CS_INTERFACE_MEMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^\s+(?:[A-Z][\w.]*|void|bool|int|long|string|float|double|decimal|object|byte|char|short|uint|ulong|dynamic)(?:<[^()=;]*>)?(?:\[\])*\??\s+([A-Za-z_]\w*)\s*(?:<[^()=;]*>)?\s*\([^)]*\)\s*;\s*$",
    )
    .unwrap()
});
/// JavaScript and TypeScript: a method in a class or an object, `  async load(id: string) {`.
static JS_METHOD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^\s+(?:(?:public|private|protected|static|async|readonly|override|abstract|get|set)\s+)*\*?\s*([A-Za-z_$][\w$]*)\s*(?:<[^>]*>)?\s*\([^)]*\)\s*(?::\s*[^{=;]+)?\{\s*$",
    )
    .unwrap()
});
/// JavaScript and TypeScript: a class member whose signature goes on the next lines, with a
/// modifier first, since a bare `  load(` is as often a call: `  private matchMonth(`,
/// `  public on<`, `  get layout(): (`, `  private decrypt = async (`, `  save = async (`.
static JS_METHOD_OPEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^\s+(?:(?:public|private|protected|static|async|override|abstract|readonly|get|set)\s+)+\*?\s*#?([A-Za-z_$][\w$]*)\s*(?:[<(][^;=]*|(?::[^=]+)?=\s*(?:async\s*)?\([^)]*)$|^\s+#?([A-Za-z_$][\w$]*)\s*=\s*async\s*\([^)]*$",
    )
    .unwrap()
});
/// JavaScript: a function assigned to a property, `app.init = function init() {`,
/// `exports.parse = async function (`, or the value of one, `  get: function getRouter() {`.
static JS_ASSIGNED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^\s*(?:[\w$]+\.)+([A-Za-z_$][\w$]*)\s*=\s*(?:async\s+)?function\b|^\s+[\w$]+\s*:\s*(?:async\s+)?function\s*\*?\s*([A-Za-z_$][\w$]*)\s*\(",
    )
    .unwrap()
});
/// JavaScript and TypeScript: a class field holding a function, `  restart = () => {`,
/// `  private onClick = (e: MouseEvent): void => {`.
static JS_FIELD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^\s+(?:(?:public|private|protected|static|readonly|override)\s+)*#?([A-Za-z_$][\w$]*)\s*(?::[^=]+)?=\s*(?:async\s+)?(?:\([^)]*\)|[A-Za-z_$][\w$]*)\s*(?::\s*[^=]+)?=>",
    )
    .unwrap()
});
/// Rust: a constant in an `impl` or a trait, `    const MAX_RETRIES: u32 = 3;`, named in capitals.
static RUST_ASSOC: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s+(?:pub(?:\([^)]*\))?\s+)?const\s+([A-Z][A-Z0-9_]*)\s*:").unwrap());
/// Java: a method on one line that opens its body, with any modifiers:
/// `    static Item parse(String raw) throws IOException {`, `    public <T> T read(Type t) {`,
/// with type annotations (`<S extends @Nullable T> Ordering<S> reverse() {`). A call
/// (`return load(a,`) never ends in `{` after its parameters.
static JAVA_METHOD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^\s+(?:(?:public|private|protected|static|final|abstract|synchronized|native|default|strictfp)\s+)*(?:<[^(){};=]*>\s+)?[A-Za-z_][\w.]*(?:<[^()=;{]*>)?(?:\[\])*\s+([A-Za-z_]\w*)\s*\([^;{]*\)\s*(?:throws\s+[\w.,\s]+)?\{\s*$",
    )
    .unwrap()
});
/// Java: a method an interface or abstract class declares without a body,
/// `    String translateName(Field f);`. Its type starts with a capital or is a primitive, so a
/// statement (`return parse(raw);`) isn't one.
static JAVA_ABSTRACT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^\s+(?:(?:public|protected|abstract|default|static)\s+)*(?:<[^(){};=]*>\s+)?(?:[A-Z][\w.]*|void|boolean|int|long|double|float|char|byte|short)(?:<[^()=;{]*>)?(?:\[\])*\s+([A-Za-z_]\w*)\s*\([^;{]*\)\s*(?:throws\s+[\w.,\s]+)?;\s*$",
    )
    .unwrap()
});
/// Java: a constant or other `static final` field, `    public static final int MAX_SIZE = 10;`,
/// also when its value starts on the next line; and an annotation type, `public @interface Expose {`.
static JAVA_CONST: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^\s*(?:(?:public|private|protected)\s+)?(?:static\s+final|final\s+static)\s+[\w.<>\[\], ?@]+?\s+([A-Za-z_]\w*)\s*(?:=|;|$)|^\s*(?:(?:public|private|protected|static|abstract)\s+)*@interface\s+([A-Za-z_]\w*)",
    )
    .unwrap()
});
/// Kotlin: `fun`, with any modifiers and a receiver (`suspend fun <T> Flow<T>.retrying(`), and the
/// classes Kotlin spells its own way: `data class`, `enum class`, `object`, `typealias`.
static KOTLIN_DEF: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^\s*(?:(?:public|private|protected|internal|override|open|abstract|final|suspend|inline|operator|infix|tailrec|external|actual|expect|data|sealed|enum|annotation|inner|value|fun)\s+)*(?:fun(?:\s*<[^>]*>)?\s+(?:[\w.<>?, ]+\.)?|class\s+|object\s+|interface\s+|typealias\s+)([A-Za-z_]\w*)",
    )
    .unwrap()
});
/// Kotlin: a property at the top of a file, with its modifiers and a receiver
/// (`internal val Response.exchangeAccessor: Exchange?`), or a `const val` in an object.
static KOTLIN_VAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?:\s*(?:(?:public|private|internal)\s+)?const\s+val|(?:(?:public|private|internal|protected|actual|expect|override|open|lateinit|inline)\s+)*(?:val|var))\s+(?:[\w<>?, ]+\.)?([A-Za-z_]\w*)",
    )
    .unwrap()
});
/// Ruby: `def self.build`, `module Billing`, and a constant in a class, `  MAX_ITEMS = 10`.
static RUBY_DEF: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*(?:def\s+(?:self\.)?|module\s+)([A-Za-z_]\w*)").unwrap());
static RUBY_CONST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s+([A-Z][A-Z0-9_]*[A-Z0-9])\s*=[^=~]").unwrap());
/// PHP: a class constant, `    public const string DRIVER = 'file';`.
static PHP_CONST: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:(?:public|private|protected|final)\s+)*const\s+(?:[A-Za-z_?\\]\w*\s+)?([A-Za-z_]\w*)\s*=")
        .unwrap()
});
/// C: a function at the start of a line, `static int resize(dict *d) {`, or whose parameters go on
/// the next lines, `int open_conn(const char *host,`. A prototype on one line ends in `;`.
static C_FN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?:(?:static|inline|extern|const|unsigned|signed|long|short|struct|enum|union|volatile|_Noreturn|__inline__)\s+)*[A-Za-z_]\w*[\s*]+([A-Za-z_]\w*)\s*\((?:[^;{]*\)\s*\{?|(?:[^;{()]|\([^()]*\))*,|\s*)\s*$",
    )
    .unwrap()
});
/// C: a macro, `#define MAX_CLIENTS 1024`.
static C_DEFINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*#\s*define\s+([A-Za-z_]\w*)").unwrap());
/// C: a struct, union or enum with its body (`struct conn *c;` only uses one), a typedef's name
/// (`typedef struct conn conn_t;`, `} conn_t;`), and a function type's: `typedef void handler_fn(int);`,
/// `typedef int (*compare_fn)(const void *,`.
static C_TYPE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:(?:static|const)\s+)*(?:typedef\s+)?(?:struct|union|enum)\s+([A-Za-z_]\w*)\s*\{|^typedef\s+[^;(]*?\b([A-Za-z_]\w*)\s*;|^\}\s*([A-Za-z_]\w*)\s*;|^typedef\s+[^;(]*\(\s*\*\s*([A-Za-z_]\w*)\s*\)|^typedef\s+[^;(]*?\b([A-Za-z_]\w*)\s*\(")
        .unwrap()
});
/// Words the patterns for every language can catch after a keyword, and aren't names:
/// `enum class Color`, `def self.build`, `const val MAX`.
const NOT_NAMES: &[&str] = &["class", "self", "object", "interface", "fun", "val"];
/// Words that open a block with parentheses the way a method does, and aren't one.
const NOT_METHODS: &[&str] = &["if", "for", "while", "switch", "catch", "with", "function", "return", "constructor"];
static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[A-Za-z_][A-Za-z0-9_]{2,}").unwrap());

/// Annotations a JVM declaration line can start with: `@Override public int size() {`.
static ANNOTATIONS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*(?:@[A-Za-z_][\w.]*(?:\([^)]*\))?\s+)+").unwrap());

/// The name a line of `path` defines, if any.
pub fn defines<'a>(path: &str, code: &'a str) -> Option<&'a str> {
    let ext = path.rsplit_once('.').map_or("", |(_, e)| e);
    // Java and Kotlin put annotations before a declaration on its own line: read the line
    // without them, at the same indentation.
    if matches!(ext, "java" | "kt" | "kts")
        && let Some(m) = ANNOTATIONS.find(code)
        && m.end() < code.len()
    {
        let indent = &code[..code.len() - code.trim_start().len()];
        let bare = format!("{indent}{}", &code[m.end()..]);
        let r = defines_at(ext, &bare)?;
        let shift = m.end() - indent.len();
        return Some(&code[r.start + shift..r.end + shift]);
    }
    defines_at(ext, code).map(|r| &code[r])
}

/// The name a line of `path` defines, given the top-level line it's under (`block`, such as
/// `const (`): what a line can't say by itself.
pub fn defines_in<'a>(path: &str, code: &'a str, block: &str) -> Option<&'a str> {
    defines(path, code).or_else(|| {
        if path.ends_with(".go") && block.starts_with("const") {
            GO_CONST_NEXT.captures(code)?.get(1).map(|m| m.as_str())
        } else {
            None
        }
    })
}

/// Whether a line starts at the left margin: the kind of line a block is under, and the kind git's
/// hunk headers name.
pub fn top_level(code: &str) -> bool {
    code.starts_with(|c: char| c.is_alphabetic() || c == '_' || c == '$')
}

/// Where in `code` (a line of a file with extension `ext`) the name it defines is.
fn defines_at(ext: &str, code: &str) -> Option<std::ops::Range<usize>> {
    // C declares variables the way other languages define types (`struct conn *c;`): only its
    // own patterns read it.
    if !matches!(ext, "c" | "h") {
        let any = [&DEF, &METHOD, &TOP, &CONST, &NESTED_TYPE, &MACRO];
        if let Some(n) = any.iter().find_map(|r| r.captures(code)?.get(1)).filter(|n| !NOT_NAMES.contains(&n.as_str()))
        {
            return Some(n.range());
        }
    }
    let lang: &[&LazyLock<Regex>] = match ext {
        "py" | "pyi" => &[&PY_VAR],
        "go" => &[&GO_BLOCK],
        "cs" => &[&CS_PROPERTY, &CS_INTERFACE_MEMBER],
        "rs" => &[&RUST_ASSOC],
        "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts" => {
            &[&JS_METHOD, &JS_FIELD, &JS_METHOD_OPEN, &JS_ASSIGNED]
        }
        "java" => &[&JAVA_METHOD, &JAVA_ABSTRACT, &JAVA_CONST],
        "kt" | "kts" => &[&KOTLIN_DEF, &KOTLIN_VAL],
        "rb" | "rake" => &[&RUBY_DEF, &RUBY_CONST],
        "php" => &[&PHP_CONST],
        "c" | "h" => &[&C_FN, &C_DEFINE, &C_TYPE],
        _ => &[],
    };
    // The first group that took part: C_TYPE has one per shape.
    lang.iter()
        .find_map(|r| r.captures(code).and_then(|c| c.iter().skip(1).flatten().next()))
        .filter(|m| !NOT_METHODS.contains(&m.as_str()) && !NOT_NAMES.contains(&m.as_str()))
        .map(|m| m.range())
}

/// What one piece of work does to names.
#[derive(Debug, Clone, Default)]
pub struct Uses {
    /// Defined by its removed lines and not by its added ones: (name, file).
    pub removed: Vec<(String, String)>,
    /// Defined by its added lines.
    pub defines: HashSet<String>,
    /// Defined by its removed lines, changed or not.
    was: HashSet<String>,
    /// Where its added lines first define each name: (file, line).
    defined_at: HashMap<String, (Arc<str>, u32)>,
    /// Used by its added lines, at the first place: name → (file, line).
    pub at: HashMap<String, (Arc<str>, u32)>,
    /// The file being read, shared by its names.
    file: Option<Arc<str>>,
}

impl Uses {
    /// One `+` or `-` line of `file`'s diff, under the top-level line `block`; `line` is an added
    /// line's number.
    pub(super) fn read(&mut self, file: &str, diff_line: &str, line: u32, block: &str) {
        let (sign, code) = diff_line.split_at(1);
        let def = defines_in(file, code, block);
        if sign == "-" {
            if let Some(n) = def {
                self.was.insert(n.to_string());
                if !self.removed.iter().any(|(r, _)| r == n) {
                    self.removed.push((n.to_string(), file.to_string()));
                }
            }
            return;
        }
        if self.file.as_deref() != Some(file) {
            self.file = Some(Arc::from(file));
        }
        let Some(f) = self.file.clone() else { return };
        if let Some(n) = def {
            self.defines.insert(n.to_string());
            self.defined_at.entry(n.to_string()).or_insert_with(|| (f.clone(), line));
        }
        for w in WORD.find_iter(code).map(|m| m.as_str()) {
            if Some(w) != def && self.at.len() < MAX_NAMES && !self.at.contains_key(w) {
                self.at.insert(w.to_string(), (f.clone(), line));
            }
        }
    }

    /// After the whole diff: a definition removed and added again was changed or moved.
    pub(super) fn settle(&mut self) {
        let again = &self.defines;
        self.removed.retain(|(n, _)| !again.contains(n));
    }

    /// Where its added lines define `name` anew: not a definition they change.
    pub fn adds(&self, name: &str) -> Option<&(Arc<str>, u32)> {
        self.defined_at.get(name).filter(|_| !self.was.contains(name))
    }

    /// Where its added lines use `name`, unless it defines `name` itself.
    pub fn uses(&self, name: &str) -> Option<&(Arc<str>, u32)> {
        self.at.get(name).filter(|_| !self.defines.contains(name))
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Break {
    /// The work that removes the definition.
    pub removes: String,
    /// The work that starts using it.
    pub user: String,
    pub name: String,
    pub defined_in: String,
    /// Where the user uses it: `path:line`.
    pub used_at: String,
}

/// Pairs of work where one removes a name the other starts using: only names of four letters or
/// more that the project defines once, and work aimed at the same branch.
pub(super) fn find(ids: &[&str], diffs: &[Diff], defined: &dyn Fn(&str) -> usize) -> Vec<Break> {
    let mut out = Vec::new();
    for (i, a) in diffs.iter().enumerate() {
        for (name, file) in a.names.removed.iter().filter(|(n, _)| n.len() >= 4 && defined(n) == 1) {
            for (j, b) in diffs.iter().enumerate() {
                if i == j || a.target != b.target || a.mass || b.mass {
                    continue;
                }
                if let Some((f, l)) = b.names.uses(name) {
                    out.push(Break {
                        removes: ids[i].to_string(),
                        user: ids[j].to_string(),
                        name: name.clone(),
                        defined_in: file.clone(),
                        used_at: format!("{f}:{l}"),
                    });
                }
            }
        }
    }
    out.truncate(100);
    out
}

/// Names many modules define by convention: two pieces of work adding one is no news.
const CONVENTIONAL: &[&str] = &[
    "init",
    "main",
    "setup",
    "setUp",
    "tearDown",
    "teardown",
    "constructor",
    "__init__",
    "__str__",
    "__repr__",
    "toString",
    "String",
    "Error",
    "default",
    "Default",
    "render",
    "handler",
    "index",
    "props",
    "Meta",
    "Config",
];

/// Two pieces of work that each add a definition of the same new name.
#[derive(Debug, Clone, Serialize)]
pub struct Twin {
    pub a: String,
    pub b: String,
    pub name: String,
    /// Where each one defines it: `path:line`.
    pub a_at: String,
    pub b_at: String,
}

/// Pairs of work aimed at the same branch that each add a definition of one new name (four letters
/// or more, not one the project defines) in the same folder: whichever merges second defines it
/// twice, or keeps a second copy of one helper.
pub(super) fn twins(ids: &[&str], diffs: &[Diff], defined: &dyn Fn(&str) -> usize) -> Vec<Twin> {
    let dir = |f: &str| f.rsplit_once('/').map_or("", |(d, _)| d).to_string();
    let mut out = Vec::new();
    for (i, a) in diffs.iter().enumerate().filter(|(_, d)| !d.mass) {
        let mut names: Vec<(&String, &(Arc<str>, u32))> =
            a.names.defined_at.iter().filter(|(n, _)| !a.names.was.contains(*n)).collect();
        names.sort();
        for (name, (fa, la)) in names {
            if name.len() < 4 || CONVENTIONAL.contains(&name.as_str()) || defined(name) > 0 {
                continue;
            }
            for (j, b) in diffs.iter().enumerate().skip(i + 1) {
                if b.mass || a.target != b.target {
                    continue;
                }
                if let Some((fb, lb)) = b.names.adds(name)
                    && dir(fa) == dir(fb)
                {
                    out.push(Twin {
                        a: ids[i].to_string(),
                        b: ids[j].to_string(),
                        name: name.clone(),
                        a_at: format!("{fa}:{la}"),
                        b_at: format!("{fb}:{lb}"),
                    });
                }
            }
        }
    }
    out.truncate(100);
    out
}

/// A watch's conflict: the work and branches it involves, its title and detail.
pub type Conflict = (Vec<String>, String, String);

/// Each break as a watch's conflict, by key.
pub fn events(rep: &ConflictReport) -> Vec<(String, Conflict)> {
    let work: HashMap<&str, &super::Work> = rep.work.iter().map(|w| (w.id.as_str(), w)).collect();
    let label = |id: &str| work.get(id).map(|w| w.label.clone()).unwrap_or_else(|| id.to_string());
    let involves = |ids: [&String; 2]| {
        let mut v: Vec<String> = ids.iter().map(|s| s.to_string()).collect();
        v.extend(ids.iter().filter_map(|id| work.get(id.as_str())?.branch.clone()));
        v
    };
    let twins = rep.twins.iter().map(|t| {
        (
            format!("twin|{}|{}|{}", (&t.a).min(&t.b), t.a.as_str().max(&t.b), t.name),
            (
                involves([&t.a, &t.b]),
                format!("{} and {} both add `{}`", label(&t.a), label(&t.b), t.name),
                format!("at {} and {}", t.a_at, t.b_at),
            ),
        )
    });
    rep.breaks
        .iter()
        .map(|b| {
            (
                format!("break|{}|{}|{}", b.removes, b.user, b.name),
                (
                    involves([&b.removes, &b.user]),
                    format!("{} removes `{}`, which {} starts using", label(&b.removes), b.name, label(&b.user)),
                    format!("defined in {}, used at {}", b.defined_in, b.used_at),
                ),
            )
        })
        .chain(twins)
        .collect()
}

/// Who uses `name` outside the checkout at `root`: other in-flight work whose added lines use it
/// (labelled), and the target branch since `root` branched from it. Each with `path:line`.
pub fn elsewhere(rep: Option<&ConflictReport>, root: &Path, name: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let branch = git::read_trimmed(root, &["rev-parse", "--abbrev-ref", "HEAD"]).filter(|b| b != "HEAD");
    let me = crate::hub::context::canon(root);
    if let Some(rep) = rep {
        for w in &rep.work {
            let mine = crate::hub::context::canon(Path::new(&w.id)) == me || (w.branch.is_some() && w.branch == branch);
            if mine {
                continue;
            }
            if let Some((f, l)) = rep.uses.get(&w.id).and_then(|u| u.uses(name)) {
                let what = if w.kind == "pull_request" { w.label.clone() } else { format!("worktree `{}`", w.label) };
                out.push((what, format!("{f}:{l}")));
            }
        }
    }
    if let Some(b) = crate::branches::behind(root, &crate::branches::settings(root), None).filter(|b| b.behind > 0)
        && let Some(mb) = git::read_trimmed(root, &["merge-base", "HEAD", &b.base])
    {
        for at in added_uses(root, &mb, &b.base_sha, name).into_iter().take(3) {
            out.push((format!("`{}` since you branched", b.base), at));
        }
    }
    out
}

/// Where the commits `from..to` add lines that use `name` (and don't define it): `path:line`.
fn added_uses(dir: &Path, from: &str, to: &str, name: &str) -> Vec<String> {
    let range = format!("{from}..{to}");
    let pick = format!("-G{name}");
    let Some(diff) = git::read(dir, &["diff", "-U0", "--no-color", "--no-ext-diff", "--no-renames", &pick, &range])
    else {
        return vec![];
    };
    let word = Regex::new(&format!(r"\b{}\b", regex::escape(name))).ok();
    let (mut file, mut line, mut out) = (String::new(), 0u32, Vec::new());
    for l in diff.lines() {
        if let Some(f) = l.strip_prefix("+++ ").and_then(|p| crate::git::diff_path(p, "b/")) {
            file = f;
        } else if let Some(rest) = l.strip_prefix("@@ -") {
            line = rest
                .split_whitespace()
                .nth(1)
                .and_then(|n| n.trim_start_matches('+').split(',').next()?.parse().ok())
                .unwrap_or(0);
        } else if let Some(code) = l.strip_prefix('+').filter(|_| !l.starts_with("+++")) {
            // The first use in each file says enough.
            let seen = out.iter().any(|o: &String| o.rsplit_once(':').is_some_and(|(f, _)| f == file));
            if !seen && word.as_ref().is_some_and(|w| w.is_match(code)) && defines(&file, code) != Some(name) {
                out.push(format!("{file}:{line}"));
            }
            line += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn diff(text: &str) -> Diff {
        let mut d = Diff { target: Some("origin/main".into()), ..Default::default() };
        super::super::parse_hunks(text, &mut d);
        d
    }

    #[test]
    fn flags_work_that_starts_using_what_other_work_removes() {
        let removes = diff(
            "diff --git a/src/parse.py b/src/parse.py\n--- a/src/parse.py\n+++ b/src/parse.py\n@@ -10,3 +9,0 @@\n-def parse_v1(raw):\n-    result = load(raw)\n-    return result\n",
        );
        assert_eq!(removes.names.removed, [("parse_v1".to_string(), "src/parse.py".to_string())]);
        let uses = diff(
            "diff --git a/src/export.py b/src/export.py\nnew file mode 100644\n--- /dev/null\n+++ b/src/export.py\n@@ -0,0 +1,3 @@\n+from parse import parse_v1\n+\n+rows = parse_v1(open('x').read())\n",
        );
        assert_eq!(uses.names.uses("parse_v1"), Some(&(Arc::from("src/export.py"), 1)));
        // A rename keeps its name: changed in place, nothing removed.
        let changed = diff(
            "diff --git a/src/parse.py b/src/parse.py\n--- a/src/parse.py\n+++ b/src/parse.py\n@@ -10 +10 @@\n-def parse_v1(raw):\n+def parse_v1(raw, strict=False):\n",
        );
        assert!(changed.names.removed.is_empty());
        let unrelated = diff("diff --git a/b.py b/b.py\n--- a/b.py\n+++ b/b.py\n@@ -1 +1 @@\n-x = 1\n+x = 2\n");

        let ids = ["pr:12", "/w/export", "/w/other", "/w/changed"];
        let all = [removes.clone(), uses.clone(), unrelated, changed];
        let b = find(&ids, &all, &|n| usize::from(n == "parse_v1"));
        assert_eq!(b.len(), 1, "{b:?}");
        assert_eq!(
            (b[0].removes.as_str(), b[0].user.as_str(), b[0].used_at.as_str()),
            ("pr:12", "/w/export", "src/export.py:1")
        );
        // A name the project defines twice could be another one's: not flagged.
        assert!(find(&ids, &all, &|_| 2).is_empty());
        // Work aimed at another branch meets it later, if ever.
        let mut elsewhere = uses;
        elsewhere.target = Some("origin/release".into());
        assert!(find(&ids[..2], &[removes, elsewhere], &|_| 1).is_empty());
    }

    /// Two agents each writing the same new helper next to each other: said, with both places.
    /// The same name changed (not added), added in another folder, or one the project already
    /// has isn't.
    #[test]
    fn flags_work_that_adds_the_same_new_name() {
        let add = |file: &str, at: u32| {
            diff(&format!(
                "diff --git a/{file} b/{file}\n--- a/{file}\n+++ b/{file}\n@@ -{at},0 +{at},4 @@\n+// getTyped reads a key as T.\n+func getTyped[T any](c *Context, key any) (t T) {{\n+\treturn\n+}}\n"
            ))
        };
        let a = add("context.go", 1196);
        let b = add("context.go", 1210);
        assert_eq!(a.names.adds("getTyped"), Some(&(Arc::from("context.go"), 1197)));
        let changed = diff(
            "diff --git a/context.go b/context.go\n--- a/context.go\n+++ b/context.go\n@@ -40 +40 @@\n-func getTyped(c *Context) {\n+func getTyped(c *Context, k any) {\n",
        );
        assert_eq!(changed.names.adds("getTyped"), None, "changed, not added");
        let other_dir = add("binding/form.go", 10);

        let ids = ["/w/a", "/w/b", "/w/changed", "/w/binding"];
        let all = [a.clone(), b.clone(), changed, other_dir];
        let t = twins(&ids, &all, &|_| 0);
        assert_eq!(t.len(), 1, "{t:?}");
        assert_eq!(
            (t[0].a.as_str(), t[0].b.as_str(), t[0].name.as_str(), t[0].a_at.as_str(), t[0].b_at.as_str()),
            ("/w/a", "/w/b", "getTyped", "context.go:1197", "context.go:1211")
        );
        // The project has it already: whichever is the copy, it isn't new.
        assert!(twins(&ids, &all, &|_| 1).is_empty());
        // Work aimed at another branch meets it later, if ever.
        let mut elsewhere = b;
        elsewhere.target = Some("origin/release".into());
        assert!(twins(&ids[..2], &[a, elsewhere], &|_| 0).is_empty());
    }

    /// A Go constant after an `iota` has no value of its own: inside a `const (` block it's a
    /// definition, inside a struct it embeds a type.
    #[test]
    fn reads_go_constants_continued_in_a_block() {
        let consts = diff(
            "diff --git a/kinds.go b/kinds.go\n--- a/kinds.go\n+++ b/kinds.go\n@@ -14 +13,0 @@ const (\n-\tCategoryMarkup // markup files\n",
        );
        assert_eq!(consts.names.removed, [("CategoryMarkup".to_string(), "kinds.go".to_string())]);
        let embedded = diff(
            "diff --git a/page.go b/page.go\n--- a/page.go\n+++ b/page.go\n@@ -6 +5,0 @@ type Page struct {\n-\tBase\n",
        );
        assert!(embedded.names.removed.is_empty(), "{:?}", embedded.names.removed);
        // The block opened inside the hunk.
        let whole = diff(
            "diff --git a/kinds.go b/kinds.go\n--- a/kinds.go\n+++ b/kinds.go\n@@ -3,4 +2,0 @@ import \"fmt\"\n-const (\n-\tKindPage Kind = iota\n-\tKindSection\n-)\n",
        );
        let mut names: Vec<&str> = whole.names.removed.iter().map(|(n, _)| n.as_str()).collect();
        names.sort();
        assert_eq!(names, ["KindPage", "KindSection"]);
        assert_eq!(defines_in("kinds.go", "\tKindSection", "const ("), Some("KindSection"));
        assert_eq!(defines_in("kinds.go", "\tKindSection", "func main() {"), None);
        assert_eq!(defines_in("kinds.go", "\tKindSection,", "const ("), None);
    }

    #[test]
    fn reads_definitions_across_languages() {
        for (code, name) in [
            ("def parse_v1(raw):", "parse_v1"),
            ("    async def fetch_all(self):", "fetch_all"),
            ("pub(crate) fn load_index() -> Index {", "load_index"),
            ("export function renderRow(p) {", "renderRow"),
            ("export const DEFAULT_LIMIT = 50", "DEFAULT_LIMIT"),
            ("func (s *Server) Serve() error {", "Serve"),
            ("class Batcher:", "Batcher"),
            ("pub const fn new(cap: usize) -> Self {", "new"),
            ("    pub(crate) unsafe fn raw_parts(&self) {", "raw_parts"),
            (r#"pub unsafe extern "C" fn gm_open(p: *const c_char) {"#, "gm_open"),
            ("export abstract class BaseStore<T> {", "BaseStore"),
            ("export const enum Mode {", "Mode"),
            ("public sealed partial class MediaEncoder : IDisposable", "MediaEncoder"),
            ("    internal static class Paths", "Paths"),
            ("public record PlaybackInfo(string Id);", "PlaybackInfo"),
            ("        public async Task<IActionResult> GetItems(Guid userId)", "GetItems"),
            ("    private static Dictionary<string, int> Counts<T>(IEnumerable<T> xs)", "Counts"),
            ("    protected override void Dispose(bool disposing)", "Dispose"),
            ("DEFAULT_TIMEOUT = 30", "DEFAULT_TIMEOUT"),
            ("MAX_ROWS: int = 1000", "MAX_ROWS"),
        ] {
            assert_eq!(defines("x.rs", code), Some(name), "{code}");
        }
        // What only some languages write as a definition.
        for (path, code, name) in [
            ("app/settings.py", "default_timeout = 30", "default_timeout"),
            ("app/log.py", "logger: Logger = get_logger(__name__)", "logger"),
            ("net/http/status.go", "\tStatusTeapot = 418", "StatusTeapot"),
            ("net/http/status.go", "\tDefaultPort int = 80", "DefaultPort"),
            ("cache.go", "\tmaxCacheEntries = 100", "maxCacheEntries"),
            ("lexer.go", "\tlexer struct {", "lexer"),
            ("Tasks/ITask.cs", "    IScheduledTask ScheduledTask { get; }", "ScheduledTask"),
            ("Models/Item.cs", "    public required string Name { get; init; }", "Name"),
            ("Models/Item.cs", "    public int Count => _items.Count;", "Count"),
            ("src/store.ts", "  async loadItems(id: string): Promise<Item[]> {", "loadItems"),
            ("src/store.js", "  static get instance() {", "instance"),
            ("src/types.ts", "  export type Row<T> = { id: T }", "Row"),
            ("src/macros.rs", "macro_rules! bail_out {", "bail_out"),
            ("Data/Context.cs", "    public DbSet<ApiKey> ApiKeys => Set<ApiKey>();", "ApiKeys"),
            (
                "Library/ILibraryManager.cs",
                "    IEnumerable<string> GetExternalUrls(BaseItem item);",
                "GetExternalUrls",
            ),
            ("Tasks/ITaskManager.cs", "    void ReloadTriggerEvents();", "ReloadTriggerEvents"),
            (
                "Library/Resolver.cs",
                "    private static (List<Guid> Closure, List<Guid> Links) ResolveRoots(Guid id)",
                "ResolveRoots",
            ),
            ("src/task/state.rs", "    const CLOSED_BIT: usize = 1;", "CLOSED_BIT"),
            ("src/task/state.rs", "    pub(crate) const MAX_REFS: usize = usize::MAX;", "MAX_REFS"),
            ("src/app.jsx", "  restart = () => {", "restart"),
            ("src/app.jsx", "  svgRef = c => {", "svgRef"),
            ("src/Explorer.tsx", "  handleMetricClick = (query: string): void => {", "handleMetricClick"),
            ("src/Explorer.tsx", "  private onScroll = async (e: Event) => {", "onScroll"),
            ("src/main/Cart.java", "    static Item parse(String raw) throws IOException {", "parse"),
            ("src/main/Cart.java", "    <T> List<T> copyOf(List<T> xs) {", "copyOf"),
            ("src/main/Cart.java", "    public static final int MAX_SIZE = 10;", "MAX_SIZE"),
            ("src/main/Cart.java", "  @Override public int size() {", "size"),
            (
                "src/main/Cart.java",
                "  @Beta @Deprecated(since = \"2\") private static final long RETRY_LIMIT = 3;",
                "RETRY_LIMIT",
            ),
            ("src/main/Cart.kt", "    @JvmStatic fun totalOf(items: List<Item>): Int {", "totalOf"),
            ("src/main/Cart.java", "  public <T extends @Nullable Item> Basket<@Nullable T> emptied() {", "emptied"),
            ("src/main/Cart.java", "  Price priceOf(Item item);", "priceOf"),
            ("src/main/Cart.java", "public @interface Discounted {", "Discounted"),
            ("src/main/Cart.java", "  private static final Map<Class<?>, Item> itemsByType =", "itemsByType"),
            ("src/main/Cart.kt", "internal val Basket.lineCount: Int", "lineCount"),
            ("src/main/Cart.kt", "actual var checkoutTimeout: Long = 30", "checkoutTimeout"),
            ("Cart.kt", "    private suspend fun refresh(id: Long): Cart {", "refresh"),
            ("Cart.kt", "fun <T> Flow<T>.retrying(times: Int): Flow<T> = this", "retrying"),
            ("Cart.kt", "enum class Status { OPEN }", "Status"),
            ("Cart.kt", "data class Line(val qty: Int)", "Line"),
            ("Cart.kt", "object Registry {", "Registry"),
            ("Cart.kt", "const val MAX_LINES = 50", "MAX_LINES"),
            ("lib/cart.rb", "  def self.build(attrs)", "build"),
            ("lib/cart.rb", "  def total", "total"),
            ("lib/cart.rb", "module Billing", "Billing"),
            ("lib/cart.rb", "    MAX_ITEMS = 10", "MAX_ITEMS"),
            ("src/Cart.php", "    public static function make(array $a): static", "make"),
            ("src/Cart.php", "    public const string DRIVER = 'file';", "DRIVER"),
            ("src/dict.c", "static int resize(dict *d, unsigned long size) {", "resize"),
            ("src/dict.c", "void *zmalloc(size_t size) {", "zmalloc"),
            ("src/dict.h", "#define DICT_OK 0", "DICT_OK"),
            ("src/dict.h", "typedef struct dictEntry {", "dictEntry"),
            ("src/dict.h", "} dictType;", "dictType"),
            ("src/dict.h", "typedef struct dict dict_t;", "dict_t"),
            ("src/conn.c", "int open_conn(const char *host,", "open_conn"),
            ("src/conn.c", "static struct peer *peer_find(struct pool *p, int (*match)(int),", "peer_find"),
            ("src/conn.c", "static void conn_close(", "conn_close"),
            ("src/conn.h", "typedef void conn_done_cb(struct conn *c, int status);", "conn_done_cb"),
            ("src/conn.h", "typedef int (*conn_cmp)(const void *a,", "conn_cmp"),
            ("src/conn.c", "static const struct codec_table {", "codec_table"),
            ("src/conn.c", "  union peer_addr {", "peer_addr"),
            ("lib/app.js", "app.listen = function listen() {", "listen"),
            ("lib/app.js", "exports.parseRange = async function (header) {", "parseRange"),
            ("lib/app.js", "  get: function getRouter() {", "getRouter"),
            ("src/dates.ts", "  private matchMonthDay(", "matchMonthDay"),
            ("src/dates.ts", "  static async loadAll<T>(", "loadAll"),
            ("src/dates.ts", "  public on<", "on"),
            ("src/dates.ts", "  get layout(): (", "layout"),
            ("src/dates.ts", "  private decrypt = async (opts: {", "decrypt"),
            ("src/dates.ts", "  save = async (", "save"),
            ("set.go", "\tSet[T comparable] struct {", "Set"),
        ] {
            assert_eq!(defines(path, code), Some(name), "{path}: {code}");
        }
        for (path, code) in [
            // Only in their own languages.
            ("app/x.rs", "default_timeout = 30"),
            ("src/store.rs", "  loadItems(id) {"),
            // A block that isn't a method, a local in Go, a short declaration, a call.
            ("src/store.ts", "  if (ready) {"),
            ("src/store.ts", "  constructor(private db: Db) {"),
            ("src/store.ts", "  describe('x', () => {"),
            ("main.go", "\tTotal := 0"),
            ("main.go", "\t\tcount = 0"),
            ("Item.cs", "        return Count > 0;"),
            ("app/x.py", "    total = 0"),
            ("app/x.py", "x == y"),
            // A call in a method's body, an object's property, an arrow kept in a local.
            ("Data/Context.cs", "        var keys = Set<ApiKey>();"),
            ("Data/Context.cs", "        return Load(id);"),
            ("Data/Context.cs", "        await SaveAsync(item);"),
            ("Data/Context.cs", "        Console.WriteLine(item);"),
            ("Data/Context.cs", "        throw new ArgumentException(nameof(id));"),
            ("src/app.jsx", "  onClick: () => {"),
            ("src/app.jsx", "  const retry = () => {"),
            ("src/app.jsx", "  this.handler = () => {"),
            ("src/app.jsx", "  if (x == y) => {"),
            ("src/task/state.rs", "    let MAX: usize = 1;"),
            // A call or a local in Java, a nested Kotlin local, C uses and prototypes.
            ("src/main/Cart.java", "        return load(a,"),
            ("src/main/Cart.java", "        Item item = parse(raw);"),
            ("src/main/Cart.java", "    @Override"),
            ("src/main/Cart.java", "    return priceOf(item);"),
            ("src/main/Cart.java", "    total = Prices.sum(items);"),
            ("src/main/Cart.kt", "    val lines = basket.lines"),
            ("Cart.kt", "    val total = lines.sum()"),
            ("Cart.kt", "    companion object {"),
            ("lib/cart.rb", "  class << self"),
            ("src/dict.c", "    struct dictEntry *de = d->table[0];"),
            ("src/dict.c", "int resize(dict *d, unsigned long size);"),
            ("src/dict.c", "    if (dictSize(d) == 0) {"),
            ("src/dict.c", "    rc = conn_open(host,"),
            ("src/dict.c", "int open_conn(const char *host, int port);"),
            // A call whose arguments go on the next lines, and an object's arrow value.
            ("src/dates.ts", "    this.load("),
            ("src/dates.ts", "  loadAll("),
            ("src/dates.ts", "  return render("),
            ("src/dates.ts", "  result = await load("),
            ("src/dates.ts", "  static count = 0;"),
            ("src/dates.ts", "  get(key);"),
            ("lib/app.js", "  var fn = function () {"),
            ("set.go", "\tsync.Mutex"),
        ] {
            assert_eq!(defines(path, code), None, "{path}: {code}");
        }
        // A variable inside a function isn't a definition other work could use.
        assert_eq!(defines("x.rs", "    let total = 0;"), None);
        assert_eq!(defines("x.rs", "total = rows(x)"), None);
        // A constructor, a field, a comparison and an indented assignment define nothing new.
        assert_eq!(defines("x.cs", "    public MediaEncoder(ILogger log)"), None);
        assert_eq!(defines("x.cs", "    private readonly ILogger _log;"), None);
        assert_eq!(defines("x.py", "DEBUG == True"), None);
        assert_eq!(defines("x.py", "    TIMEOUT = 5"), None);
    }
}

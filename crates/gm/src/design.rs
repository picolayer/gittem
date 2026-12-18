//! Design systems: what a project's UI is built from, so agents reuse it instead of inventing.
//!
//! Per web app (a package.json with React, Vue, Svelte or Solid): the shadcn `components.json`,
//! design tokens from CSS (`@theme`, `:root` and `.dark` custom properties) and W3C token files
//! (`*.tokens.json`), the component inventory (exported components, their `cva` variants,
//! Storybook stories), and written guidance (DESIGN.md). From that, a DESIGN.md for agents and
//! checks that keep changes on the system (no hard-coded colors, use the shared components).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Clone, Serialize)]
pub struct Token {
    /// CSS custom property or token path, e.g. `--primary`, `color.brand.500`.
    pub name: String,
    /// color | radius | font | shadow | spacing | other
    pub kind: &'static str,
    pub light: Option<String>,
    pub dark: Option<String>,
    /// File it was read from.
    pub source: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct VariantGroup {
    pub name: String,
    pub options: Vec<String>,
    pub default: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Component {
    pub name: String,
    pub path: String,
    /// primitive (in the UI kit folder) | composite
    pub kind: &'static str,
    /// Other components exported by the same file (e.g. CardHeader next to Card).
    pub parts: Vec<String>,
    pub variants: Vec<VariantGroup>,
    /// Storybook stories file and its story names.
    pub stories: Option<(String, Vec<String>)>,
    /// Files that use it (by import), as a measure of how shared it is.
    pub used_by: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct App {
    /// Folder of the app, relative to the project.
    pub root: String,
    pub name: Option<String>,
    /// react | vue | svelte | solid | preact
    pub framework: &'static str,
    /// vite | next | remix | astro | other
    pub bundler: &'static str,
    pub shadcn: Option<Value>,
    /// The global stylesheet (tokens and base styles), relative to the app root.
    pub css: Option<String>,
    pub icon_library: Option<String>,
    pub fonts: Vec<String>,
    pub tokens: Vec<Token>,
    pub components: Vec<Component>,
    /// The folder of shared primitives (e.g. src/components/ui), relative to the app root.
    pub ui_dir: Option<String>,
    /// Component library the app builds on: shadcn/ui, MUI, Chakra UI, Mantine, Ant Design, …
    pub libraries: Vec<String>,
    /// A theme module (MUI/Chakra/… themes live in code, not CSS), relative to the app root.
    pub theme_file: Option<String>,
    /// Written guidance inside the app (STYLEGUIDE.md, DESIGN.md), relative to the repo.
    pub guidance: Vec<String>,
    /// Storybook config present.
    pub storybook: bool,
    /// Why gittem can't serve live previews of this app (None: it can: a Vite app with its dependencies installed).
    pub preview_blocker: Option<String>,
    /// Where components drift from the system: duplicates, merge candidates, bypassed wrappers,
    /// literal styles, unused components.
    pub issues: Vec<crate::design_issues::DesignIssue>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DesignSystem {
    pub apps: Vec<App>,
    /// Written guidance found in the repo (DESIGN.md and friends).
    pub guidance: Vec<String>,
    pub duration_ms: u64,
}

fn skip_dir(name: &str) -> bool {
    matches!(
        name,
        "node_modules"
            | ".git"
            | "target"
            | "dist"
            | "build"
            | ".next"
            | ".venv"
            | "venv"
            | "__pycache__"
            | "coverage"
            | ".turbo"
            | "storybook-static"
            | "out"
    )
}

fn walk(root: &Path, max_depth: Option<usize>) -> impl Iterator<Item = ignore::DirEntry> {
    let mut b = ignore::WalkBuilder::new(root);
    b.hidden(true).filter_entry(|e| !e.file_name().to_str().map(skip_dir).unwrap_or(false));
    if let Some(d) = max_depth {
        b.max_depth(Some(d));
    }
    b.build().flatten()
}

fn rel(root: &Path, p: &Path) -> String {
    p.strip_prefix(root).unwrap_or(p).to_string_lossy().replace('\\', "/")
}

pub fn detect(root: &Path) -> DesignSystem {
    let start = std::time::Instant::now();
    let mut apps = Vec::new();
    for e in walk(root, Some(6)) {
        if e.file_name() != "package.json" {
            continue;
        }
        let dir = e.path().parent().unwrap_or(root);
        let Ok(pkg) =
            std::fs::read_to_string(e.path()).map(|t| serde_json::from_str::<Value>(&t).unwrap_or(Value::Null))
        else {
            continue;
        };
        let has =
            |n: &str| ["dependencies", "devDependencies", "peerDependencies"].iter().any(|k| pkg[k].get(n).is_some());
        let framework = if has("react") || has("next") {
            "react"
        } else if has("vue") || has("nuxt") {
            "vue"
        } else if has("svelte") || has("@sveltejs/kit") {
            "svelte"
        } else if has("solid-js") {
            "solid"
        } else if has("preact") {
            "preact"
        } else {
            continue;
        };
        // A library of components with no app around it still counts; skip pure tooling packages.
        let src = dir.join("src");
        let has_ui = src.is_dir() || dir.join("app").is_dir() || dir.join("components").is_dir();
        if !has_ui {
            continue;
        }
        let bundler = if has("next") {
            "next"
        } else if has("@remix-run/react") || has("@react-router/dev") {
            "remix"
        } else if has("astro") {
            "astro"
        } else if has("vite") || dir.join("vite.config.ts").exists() || dir.join("vite.config.js").exists() {
            "vite"
        } else {
            "other"
        };
        apps.push(read_app(root, dir, &pkg, framework, bundler));
    }
    apps.sort_by(|a, b| b.components.len().cmp(&a.components.len()).then(a.root.cmp(&b.root)));
    let mut guidance = Vec::new();
    for e in walk(root, Some(4)) {
        let n = e.file_name().to_string_lossy().to_ascii_lowercase();
        if matches!(
            n.as_str(),
            "design.md"
                | "design-system.md"
                | "design_system.md"
                | "styleguide.md"
                | "style-guide.md"
                | "ui-guidelines.md"
        ) {
            guidance.push(rel(root, e.path()));
        }
    }
    guidance.sort();
    DesignSystem { apps, guidance, duration_ms: start.elapsed().as_millis() as u64 }
}

fn read_app(root: &Path, dir: &Path, pkg: &Value, framework: &'static str, bundler: &'static str) -> App {
    let shadcn: Option<Value> =
        std::fs::read_to_string(dir.join("components.json")).ok().and_then(|t| serde_json::from_str(&t).ok());
    let base = if dir.join("src").is_dir() { "src/" } else { "" };
    // The shadcn ui alias (@/components/ui) → a folder, else the usual places.
    let ui_dir = shadcn
        .as_ref()
        .and_then(|s| s["aliases"]["ui"].as_str())
        .map(|a| format!("{base}{}", a.trim_start_matches("@/").trim_start_matches("~/")))
        .or_else(|| {
            ["src/components/ui", "components/ui", "src/ui", "src/components/primitives"]
                .iter()
                .find(|d| dir.join(d).is_dir())
                .map(|d| d.to_string())
        })
        .filter(|d| dir.join(d).is_dir());
    let css = shadcn
        .as_ref()
        .and_then(|s| s["tailwind"]["css"].as_str().map(String::from))
        .filter(|c| dir.join(c).is_file())
        .or_else(|| {
            [
                "src/index.css",
                "src/app/globals.css",
                "app/globals.css",
                "src/styles/globals.css",
                "styles/globals.css",
                "src/global.css",
                "src/main.css",
                "src/styles.css",
                "src/App.css",
            ]
            .iter()
            .find(|c| dir.join(c).is_file())
            .map(|c| c.to_string())
        });

    let mut tokens: Vec<Token> = Vec::new();
    let mut fonts: BTreeSet<String> = BTreeSet::new();
    let mut component_files: Vec<PathBuf> = Vec::new();
    let mut stories: Vec<PathBuf> = Vec::new();
    let mut all_code: Vec<PathBuf> = Vec::new();
    for e in walk(dir, None) {
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        if p != dir && p.is_dir() && p.join("package.json").exists() {
            continue; // nested package: its own app
        }
        if name.ends_with(".css") && p.is_file() {
            if let Ok(t) = std::fs::read_to_string(p) {
                css_tokens(&t, &rel(dir, p), &mut tokens);
            }
        } else if name.ends_with(".tokens.json")
            || (name.ends_with(".json") && p.parent().is_some_and(|d| d.ends_with("tokens")))
        {
            if let Ok(Ok(v)) = std::fs::read_to_string(p).map(|t| serde_json::from_str::<Value>(&t)) {
                w3c_tokens(&v, "", &rel(dir, p), &mut tokens);
            }
        } else if [".stories.tsx", ".stories.ts", ".stories.jsx", ".stories.js"].iter().any(|s| name.ends_with(s)) {
            stories.push(p.to_path_buf());
        } else if [".tsx", ".jsx", ".vue", ".svelte"].iter().any(|s| name.ends_with(s))
            && !name.contains(".test.")
            && !name.contains(".spec.")
        {
            component_files.push(p.to_path_buf());
            all_code.push(p.to_path_buf());
        } else if name.ends_with(".ts") || name.ends_with(".js") {
            all_code.push(p.to_path_buf());
        }
    }
    // Font families from tokens, too (--font-sans: "Geist Variable", ...).
    for t in tokens.iter().filter(|t| t.kind == "font") {
        if let Some(v) = &t.light {
            if let Some(first) = v.split(',').next() {
                let f = first.trim().trim_matches(['"', '\'']).to_string();
                if !f.starts_with("var(")
                    && !f.is_empty()
                    && !["ui-sans-serif", "ui-monospace", "system-ui", "sans-serif", "monospace"].contains(&f.as_str())
                {
                    fonts.insert(f);
                }
            }
        }
    }
    // Keep one entry per name (a later @theme mapping may repeat a :root color).
    let mut seen = BTreeSet::new();
    tokens.retain(|t| seen.insert(t.name.clone()));

    let mut components = Vec::new();
    let story_map: BTreeMap<String, (String, Vec<String>)> = stories
        .iter()
        .filter_map(|s| {
            let text = std::fs::read_to_string(s).ok()?;
            let stem = s.file_name()?.to_string_lossy().split(".stories").next()?.to_string();
            let names: Vec<String> = text
                .lines()
                .filter_map(|l| {
                    l.strip_prefix("export const ")
                        .and_then(|r| r.split(|c: char| !c.is_alphanumeric() && c != '_').next())
                })
                .map(String::from)
                .collect();
            Some((stem.to_ascii_lowercase(), (rel(dir, s), names)))
        })
        .collect();
    let importers = import_counts(dir, &all_code);
    for f in &component_files {
        let Ok(text) = std::fs::read_to_string(f) else { continue };
        let r = rel(dir, f);
        let exported = exported_components(&text);
        if exported.is_empty() {
            continue;
        }
        let stem = f.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let primary = exported
            .iter()
            .find(|n| n.to_ascii_lowercase().replace('-', "") == stem.to_ascii_lowercase().replace(['-', '_'], ""))
            .cloned()
            .unwrap_or_else(|| exported[0].clone());
        let in_ui = ui_dir.as_ref().is_some_and(|u| r.starts_with(&format!("{u}/")));
        // Only the UI kit and files that look like reusable components (not pages, routes, apps).
        let looks_page = r.contains("/pages/")
            || r.contains("/routes/")
            || r.starts_with("app/")
            || r.starts_with("src/app/")
            || stem == "App"
            || stem == "main"
            || stem.ends_with("Page")
            || stem == "page"
            || stem == "layout";
        if !in_ui && (looks_page || !r.contains("components")) {
            continue;
        }
        let stem_path = r.rsplit_once('.').map(|(a, _)| a).unwrap_or(&r);
        let stem_path = stem_path.strip_suffix("/index").unwrap_or(stem_path);
        let used_by = importers.get(stem_path).copied().unwrap_or(0);
        components.push(Component {
            stories: story_map.get(&stem.to_ascii_lowercase()).cloned(),
            parts: exported.iter().filter(|n| **n != primary).cloned().collect(),
            variants: cva_variants(&text),
            kind: if in_ui { "primitive" } else { "composite" },
            name: primary,
            path: r,
            used_by,
        });
    }
    components.sort_by(|a, b| a.kind.cmp(b.kind).reverse().then(b.used_by.cmp(&a.used_by)).then(a.name.cmp(&b.name)));
    let dep = |n: &str| ["dependencies", "devDependencies"].iter().any(|k| pkg[k].get(n).is_some());
    let mut libraries: Vec<String> = [
        ("@mui/material", "MUI"),
        ("@chakra-ui/react", "Chakra UI"),
        ("@mantine/core", "Mantine"),
        ("antd", "Ant Design"),
        ("@radix-ui/themes", "Radix Themes"),
        ("@headlessui/react", "Headless UI"),
        ("@base-ui/react", "Base UI"),
        ("@base-ui-components/react", "Base UI"),
        ("react-aria-components", "React Aria"),
        ("@heroui/react", "HeroUI"),
        ("tailwindcss", "Tailwind CSS"),
        ("styled-components", "styled-components"),
        ("@emotion/react", "Emotion"),
    ]
    .iter()
    .filter(|(n, _)| dep(n))
    .map(|(_, l)| l.to_string())
    .collect();
    if pkg["dependencies"].as_object().is_some_and(|d| d.keys().any(|k| k.starts_with("@radix-ui/react-")))
        && !libraries.iter().any(|l| l == "Radix Themes")
    {
        libraries.push("Radix UI".into());
    }
    if shadcn.is_some() {
        libraries.insert(0, "shadcn/ui".into());
    }
    libraries.dedup();
    let theme_file = [
        "src/theme/theme.ts",
        "src/theme/index.ts",
        "src/theme.ts",
        "theme/theme.ts",
        "theme/index.ts",
        "theme.ts",
        "src/styles/theme.ts",
        "src/theme/theme.tsx",
        "tailwind.config.ts",
        "tailwind.config.js",
    ]
    .iter()
    .find(|f| dir.join(f).is_file())
    .map(|f| f.to_string());
    let mut guidance: Vec<String> = [
        "DESIGN.md",
        "STYLEGUIDE.md",
        "STYLE_GUIDE.md",
        "design-system.md",
        "docs/DESIGN.md",
        "docs/design-system.md",
        "docs/STYLEGUIDE.md",
    ]
    .iter()
    .filter(|f| dir.join(f).is_file())
    .map(|f| rel(root, &dir.join(f)))
    .collect();
    guidance.dedup();
    let storybook = dir.join(".storybook").is_dir();
    let preview_blocker = preview_support(dir).err();
    let issues = crate::design_issues::analyze(dir, &components, &all_code, ui_dir.as_deref());
    App {
        issues,
        libraries,
        theme_file,
        guidance,
        storybook,
        preview_blocker,
        root: rel(root, dir).trim_end_matches('/').to_string(),
        name: pkg["name"].as_str().map(String::from),
        framework,
        bundler,
        icon_library: shadcn.as_ref().and_then(|s| s["iconLibrary"].as_str().map(String::from)).or_else(|| {
            [
                "lucide-react",
                "@heroicons/react",
                "@tabler/icons-react",
                "react-icons",
                "@phosphor-icons/react",
                "@mui/icons-material",
                "@radix-ui/react-icons",
            ]
            .iter()
            .find(|n| pkg["dependencies"].get(**n).is_some())
            .map(|n| n.to_string())
        }),
        shadcn,
        css,
        fonts: fonts.into_iter().collect(),
        tokens,
        components,
        ui_dir,
    }
}

/// How many files import each module, keyed by its path without extension (relative to the app).
/// Resolves relative imports and the usual `@/` / `~/` aliases to `src/`.
fn import_counts(dir: &Path, files: &[PathBuf]) -> std::collections::HashMap<String, usize> {
    let base = if dir.join("src").is_dir() { "src/" } else { "" };
    let read = |p: &PathBuf| -> Option<BTreeSet<String>> {
        let text = std::fs::read_to_string(p).ok()?;
        let from_dir = p.parent()?.strip_prefix(dir).ok()?.to_path_buf();
        let mut out = BTreeSet::new();
        for line in text.lines() {
            let l = line.trim_start();
            if !(l.starts_with("import") || l.starts_with("export") || l.starts_with("} from") || l.contains("import("))
            {
                continue;
            }
            for q in ['"', '\''] {
                let mut parts = l.split(q);
                parts.next();
                let Some(spec) = parts.next() else { continue };
                let resolved = if let Some(r) = spec.strip_prefix("@/").or_else(|| spec.strip_prefix("~/")) {
                    format!("{base}{r}")
                } else if spec.starts_with('.') {
                    let mut acc: Vec<String> =
                        from_dir.components().map(|c| c.as_os_str().to_string_lossy().to_string()).collect();
                    for seg in spec.split('/') {
                        match seg {
                            "." | "" => {}
                            ".." => {
                                acc.pop();
                            }
                            s => acc.push(s.to_string()),
                        }
                    }
                    acc.join("/")
                } else {
                    continue;
                };
                let r = resolved
                    .rsplit_once('.')
                    .filter(|(_, ext)| matches!(*ext, "tsx" | "ts" | "jsx" | "js" | "vue" | "svelte"))
                    .map(|(a, _)| a.to_string())
                    .unwrap_or(resolved);
                out.insert(r.strip_suffix("/index").map(String::from).unwrap_or(r));
            }
        }
        Some(out)
    };
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(16);
    let chunk = files.len().div_ceil(threads).max(1);
    let per_file: Vec<BTreeSet<String>> = std::thread::scope(|sc| {
        let hs: Vec<_> =
            files.chunks(chunk).map(|c| sc.spawn(move || c.iter().filter_map(read).collect::<Vec<_>>())).collect();
        hs.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    });
    let mut counts = std::collections::HashMap::new();
    for set in per_file {
        for k in set {
            *counts.entry(k).or_insert(0) += 1;
        }
    }
    counts
}

fn token_kind(name: &str, value: &str) -> &'static str {
    let n = name.to_ascii_lowercase();
    let v = value.trim().to_ascii_lowercase();
    if n.contains("radius") {
        "radius"
    } else if n.contains("font") && !n.contains("weight") && !n.contains("size") {
        "font"
    } else if n.contains("shadow") {
        "shadow"
    } else if n.starts_with("--spacing") || n.contains("space") {
        "spacing"
    } else if v.starts_with('#') || v.starts_with("rgb") || v.starts_with("hsl") || v.starts_with("oklch") || v.starts_with("oklab") || v.starts_with("lab(") || v.starts_with("color-mix") || n.starts_with("--color-") || v.starts_with("var(--color")
        // shadcn v3 style "222.2 84% 4.9%"
        || (v.split_whitespace().count() == 3 && v.split_whitespace().all(|p| p.trim_end_matches('%').parse::<f32>().is_ok()))
    {
        "color"
    } else {
        "other"
    }
}

/// Custom properties in `:root`, `.dark` and `@theme` blocks.
fn css_tokens(css: &str, source: &str, out: &mut Vec<Token>) {
    let mut i = 0;
    let b = css.as_bytes();
    while let Some(open) = css[i..].find('{').map(|o| o + i) {
        let selector = css[..open].rsplit(['}', ';']).next().unwrap_or("").trim().to_string();
        // Find the matching close brace.
        let mut depth = 0;
        let mut close = open;
        for (k, &c) in b.iter().enumerate().skip(open) {
            if c == b'{' {
                depth += 1;
            } else if c == b'}' {
                depth -= 1;
                if depth == 0 {
                    close = k;
                    break;
                }
            }
        }
        if close == open {
            break;
        }
        let sel = selector.split("*/").last().unwrap_or(&selector).trim();
        let mode = if sel == ":root" || sel.starts_with("@theme") || sel == "html" || sel == ":host" {
            Some(false)
        } else if sel == ".dark"
            || sel == "[data-theme=\"dark\"]"
            || sel == ":root.dark"
            || sel == ".dark:root"
            || sel == "html.dark"
        {
            Some(true)
        } else {
            None
        };
        if let Some(dark) = mode {
            for decl in css[open + 1..close].split(';') {
                let decl = decl.split("*/").last().unwrap_or(decl).trim();
                let Some((name, value)) = decl.split_once(':') else { continue };
                let name = name.trim();
                if !name.starts_with("--") || name.contains('*') {
                    continue;
                }
                let value = value.trim().to_string();
                let kind = token_kind(name, &value);
                match out.iter_mut().find(|t| t.name == name) {
                    Some(t) if dark => t.dark = Some(value),
                    Some(_) => {}
                    None => out.push(Token {
                        name: name.to_string(),
                        kind,
                        light: (!dark).then(|| value.clone()),
                        dark: dark.then_some(value),
                        source: source.to_string(),
                    }),
                }
            }
            i = close + 1;
        } else {
            // Descend into other blocks (e.g. @layer base { :root { … } }).
            i = open + 1;
        }
    }
}

/// W3C design tokens: objects with `$value` (and `$type`).
fn w3c_tokens(v: &Value, path: &str, source: &str, out: &mut Vec<Token>) {
    let Some(obj) = v.as_object() else { return };
    if let Some(val) = obj.get("$value").or_else(|| obj.get("value")) {
        let value = match val {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        let kind = match obj.get("$type").or_else(|| obj.get("type")).and_then(|t| t.as_str()) {
            Some("color") => "color",
            Some("dimension") if path.contains("radius") => "radius",
            Some("dimension") | Some("spacing") => "spacing",
            Some("fontFamily") => "font",
            Some("shadow") => "shadow",
            _ => token_kind(path, &value),
        };
        out.push(Token { name: path.to_string(), kind, light: Some(value), dark: None, source: source.to_string() });
        return;
    }
    for (k, child) in obj {
        if k.starts_with('$') {
            continue;
        }
        let p = if path.is_empty() { k.clone() } else { format!("{path}.{k}") };
        w3c_tokens(child, &p, source, out);
    }
}

/// Exported PascalCase components: `export function X`, `export const X =`, `export default
/// function X`, and names in `export { X, Y }` that are declared as functions or consts here.
fn exported_components(text: &str) -> Vec<String> {
    let pascal = |s: &str| {
        s.chars().next().is_some_and(|c| c.is_ascii_uppercase())
            && s.chars().any(|c| c.is_ascii_lowercase())
            && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    };
    let ident = |s: &str| s.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).next().unwrap_or("").to_string();
    let mut out: Vec<String> = Vec::new();
    let mut declared: BTreeSet<String> = BTreeSet::new();
    for line in text.lines() {
        let l = line.trim_start();
        for pre in ["export default function ", "export function ", "export const ", "function ", "const "] {
            if let Some(rest) = l.strip_prefix(pre) {
                let n = ident(rest);
                if pascal(&n) {
                    declared.insert(n.clone());
                    if pre.starts_with("export") && !out.contains(&n) {
                        out.push(n);
                    }
                }
                break;
            }
        }
    }
    for line in text.lines() {
        if let Some(n) = line.trim().strip_prefix("export default ") {
            let n = ident(n);
            if declared.contains(&n) && !out.contains(&n) {
                out.insert(0, n);
            }
        }
    }
    let mut rest = text;
    while let Some(i) = rest.find("export {") {
        let after = &rest[i + 8..];
        let Some(end) = after.find('}') else { break };
        for part in after[..end].split(',') {
            let n = ident(part.trim().split(" as ").last().unwrap_or("").trim());
            let src = ident(part.trim());
            if pascal(&n) && declared.contains(&src) && !out.contains(&n) {
                out.push(n);
            }
        }
        rest = &after[end..];
    }
    // Context providers and type-only names aren't components to preview.
    out.retain(|n| {
        !n.ends_with("Context") && !n.ends_with("Props") && !n.ends_with("Provider") || n == "TooltipProvider"
    });
    out
}

/// Variant groups of `cva(base, { variants: { group: { option: … } }, defaultVariants: { … } })`.
pub fn cva_variants(text: &str) -> Vec<VariantGroup> {
    let mut groups: Vec<VariantGroup> = Vec::new();
    let mut from = 0;
    while let Some(i) = text[from..].find("cva(").map(|i| i + from) {
        from = i + 4;
        let Some(v) = text[i..].find("variants:").map(|v| v + i) else { break };
        if let Some(obj) = object_after(text, v + "variants:".len()) {
            for (g, body) in keys(obj) {
                let options: Vec<String> =
                    body.map(|b| keys(b).into_iter().map(|(k, _)| k).collect()).unwrap_or_default();
                if !options.is_empty() && !groups.iter().any(|x| x.name == g) {
                    groups.push(VariantGroup { name: g, options, default: None });
                }
            }
        }
        if let Some(d) = text[i..].find("defaultVariants:").map(|d| d + i) {
            if let Some(obj) = object_after(text, d + "defaultVariants:".len()) {
                for line in obj.split([',', '\n']) {
                    if let Some((k, val)) = line.split_once(':') {
                        let k = k.trim().trim_matches(['"', '\'']);
                        let val = val.trim().trim_matches(['"', '\'', ' ']);
                        if let Some(g) = groups.iter_mut().find(|g| g.name == k) {
                            g.default = Some(val.to_string());
                        }
                    }
                }
            }
        }
    }
    groups
}

/// The `{ … }` that starts at or after `from` (string-aware), without the braces.
fn object_after(text: &str, from: usize) -> Option<&str> {
    let start = text[from..].find('{')? + from;
    let b = text.as_bytes();
    let (mut depth, mut quote) = (0i32, None::<u8>);
    for (k, &c) in b.iter().enumerate().skip(start) {
        match quote {
            Some(q) if c == q && b[k - 1] != b'\\' => quote = None,
            Some(_) => {}
            None => match c {
                b'"' | b'\'' | b'`' => quote = Some(c),
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(&text[start + 1..k]);
                    }
                }
                _ => {}
            },
        }
    }
    None
}

/// Top-level keys of an object body, with the nested object body when the value is one.
fn keys(body: &str) -> Vec<(String, Option<&str>)> {
    let b = body.as_bytes();
    let mut out = Vec::new();
    let (mut depth, mut quote) = (0i32, None::<u8>);
    let mut key_start = Some(0usize);
    let mut k = 0;
    while k < b.len() {
        let c = b[k];
        match quote {
            Some(q) => {
                if c == q && b[k - 1] != b'\\' {
                    quote = None;
                }
            }
            None => match c {
                b'"' | b'\'' | b'`' => quote = Some(c),
                b'{' | b'[' | b'(' => depth += 1,
                b'}' | b']' | b')' => depth -= 1,
                b',' if depth == 0 => key_start = Some(k + 1),
                b':' if depth == 0 => {
                    if let Some(s) = key_start.take() {
                        let key = body[s..k].trim().trim_matches(['"', '\'']).to_string();
                        if !key.is_empty() && !key.starts_with("//") {
                            let nested = body[k + 1..]
                                .trim_start()
                                .starts_with('{')
                                .then(|| object_after(body, k + 1))
                                .flatten();
                            out.push((key.lines().last().unwrap_or("").trim().to_string(), nested));
                        }
                    }
                }
                _ => {}
            },
        }
        k += 1;
    }
    out
}

// ---- guidance for agents ----

/// A DESIGN.md for agents, generated from what is in the repo.
pub fn guide(ds: &DesignSystem) -> String {
    use std::fmt::Write;
    let mut o = String::new();
    let _ = writeln!(o, "# Design system\n");
    let _ = writeln!(
        o,
        "Generated by gittem from the code. Agents: build UI from what is listed here. Reuse a component before writing a new one, and style with the tokens, never with literal colors.\n"
    );
    for app in ds.apps.iter().filter(|a| !a.components.is_empty() || !a.tokens.is_empty()) {
        let at = |p: &str| if app.root.is_empty() { p.to_string() } else { format!("{}/{p}", app.root) };
        let root = if app.root.is_empty() { "(repo root)".to_string() } else { format!("`{}`", app.root) };
        let _ = writeln!(o, "## {} {}\n", app.name.as_deref().unwrap_or("app"), root);
        let mut facts = vec![format!("{} with {}", app.framework, app.bundler)];
        if let Some(s) = &app.shadcn {
            facts.push(format!("shadcn/ui (style `{}`)", s["style"].as_str().unwrap_or("default")));
        }
        if let Some(i) = &app.icon_library {
            facts.push(format!("icons: {i}"));
        }
        if !app.fonts.is_empty() {
            facts.push(format!("fonts: {}", app.fonts.join(", ")));
        }
        if !app.libraries.is_empty() {
            facts.push(format!("built on {}", app.libraries.join(", ")));
        }
        if let Some(c) = &app.css {
            facts.push(format!("tokens and base styles: `{}`", at(c)));
        }
        if let Some(t) = &app.theme_file {
            facts.push(format!("theme: `{}`", at(t)));
        }
        let _ = writeln!(o, "{}.\n", facts.join(" · "));
        for g in &app.guidance {
            let _ = writeln!(o, "Read `{g}` first: it is the team's own guide and wins over this file.\n");
        }
        let colors: Vec<&Token> =
            app.tokens.iter().filter(|t| t.kind == "color" && !t.name.starts_with("--color-")).collect();
        if !colors.is_empty() {
            let _ = writeln!(
                o,
                "### Colors\n\nUse these through their utilities (`bg-primary`, `text-muted-foreground`, `border-border`) or `var(--name)`. They switch with the theme.\n"
            );
            for t in colors.iter().take(60) {
                let _ = writeln!(
                    o,
                    "- `{}`: {}{}",
                    t.name,
                    t.light.as_deref().unwrap_or("—"),
                    t.dark.as_deref().map(|d| format!(" (dark: {d})")).unwrap_or_default()
                );
            }
            let _ = writeln!(o);
        }
        let radii: Vec<&Token> = app.tokens.iter().filter(|t| t.kind == "radius").collect();
        if !radii.is_empty() {
            let _ = writeln!(
                o,
                "### Radius\n\n{}\n",
                radii.iter().map(|t| format!("`{}`", t.name)).collect::<Vec<_>>().join(", ")
            );
        }
        let prims: Vec<&Component> = app.components.iter().filter(|c| c.kind == "primitive").collect();
        if !prims.is_empty() {
            let _ = writeln!(
                o,
                "### Components (`{}`)\n\nUse these instead of raw elements (`<button>`, `<input>`, `<select>`, `<dialog>`):\n",
                at(app.ui_dir.as_deref().unwrap_or("ui"))
            );
            for c in &prims {
                let v = c
                    .variants
                    .iter()
                    .map(|g| format!("{}: {}", g.name, g.options.join(" | ")))
                    .collect::<Vec<_>>()
                    .join("; ");
                let _ = writeln!(
                    o,
                    "- `{}` ({}){}{}",
                    c.name,
                    at(&c.path),
                    if c.parts.is_empty() { String::new() } else { format!(" with {}", c.parts.join(", ")) },
                    if v.is_empty() { String::new() } else { format!(". Variants: {v}") }
                );
            }
            let _ = writeln!(o);
        }
        let comps: Vec<&Component> = app.components.iter().filter(|c| c.kind == "composite").take(40).collect();
        if !comps.is_empty() {
            let _ = writeln!(o, "### Shared components\n");
            for c in comps {
                let _ = writeln!(o, "- `{}` ({}), used in {} file(s)", c.name, at(&c.path), c.used_by);
            }
            let _ = writeln!(o);
        }
    }
    let _ = writeln!(o, "## Rules\n");
    let _ = writeln!(
        o,
        "- No literal colors (`#hex`, `rgb()`, `oklch()`, arbitrary `bg-[#…]`) in components: use a token. Add a token if one is missing."
    );
    let _ =
        writeln!(o, "- No raw interactive elements where a component exists: `Button`, `Input`, `Select`, `Dialog`, …");
    let _ = writeln!(
        o,
        "- New variants go into the component's `cva` variants, not into one-off class strings at the call site."
    );
    let _ = writeln!(o, "- Check both light and dark themes. Previews: gittem → Design system.");
    o
}

/// Checks (for `.gittem/checks.yaml`) that keep changes on the design system.
pub fn suggested_checks(ds: &DesignSystem) -> String {
    use std::fmt::Write;
    let mut o = String::new();
    for app in ds.apps.iter().filter(|a| a.framework == "react" && !a.components.is_empty()) {
        let root = if app.root.is_empty() { String::new() } else { format!("{}/", app.root) };
        let src = if app.components.iter().all(|c| c.path.starts_with("src/")) { "src/" } else { "" };
        let slug: String = app.root.replace('/', "-");
        let slug = if slug.is_empty() { "app".to_string() } else { slug };
        let ui = app.ui_dir.as_deref().map(|u| format!("{root}{u}/**")).unwrap_or_default();
        let _ = writeln!(o, "  - id: {slug}-no-literal-colors");
        let _ = writeln!(
            o,
            "    description: Components use design tokens, not literal colors ({root}{})",
            app.css.as_deref().unwrap_or("tokens")
        );
        let _ = writeln!(o, "    kind: forbid_pattern");
        // Hex colors are 3, 4, 6 or 8 digits (so `#12345` isn't one); comments are skipped (`PR #150`).
        let _ = writeln!(
            o,
            "    pattern: '(^|[^\\w.$&#])#([0-9a-fA-F]{{8}}|[0-9a-fA-F]{{6}}|[0-9a-fA-F]{{3,4}})\\b|\\b(rgba?|hsla?|oklch)\\(|-\\[(#|rgb|hsl|oklch)'"
        );
        let _ = writeln!(o, "    code_only: true");
        let _ = writeln!(o, "    paths: '{root}{src}**/*.{{tsx,jsx}}'");
        let mut except: Vec<String> = vec!["**/*.test.*".into(), "**/*.spec.*".into(), "**/*.stories.*".into()];
        if !ui.is_empty() {
            except.push(ui.clone());
        }
        if let Some(t) = &app.theme_file {
            except.push(format!(
                "{root}{}",
                t.rsplit_once('/').map(|(d, _)| format!("{d}/**")).unwrap_or_else(|| t.clone())
            ));
        }
        if !except.is_empty() {
            let _ =
                writeln!(o, "    except: [{}]", except.iter().map(|e| format!("'{e}'")).collect::<Vec<_>>().join(", "));
        }
        if app.components.iter().any(|c| c.name == "Button" && c.kind == "primitive") {
            let _ = writeln!(o, "\n  - id: {slug}-use-button");
            let _ = writeln!(o, "    description: Use the Button component instead of a raw <button>");
            let _ = writeln!(o, "    kind: forbid_pattern");
            let _ = writeln!(o, "    pattern: '<button[\\s>]'");
            let _ = writeln!(o, "    paths: '{root}{src}**/*.{{tsx,jsx}}'");
            if !ui.is_empty() {
                let _ = writeln!(o, "    except: ['{ui}']");
            }
            let _ = writeln!(o, "    severity: warning");
        }
        let _ = writeln!(o);
    }
    o
}

// ---- live previews ----

const GALLERY: &str = include_str!("../assets/preview/gallery.tsx");

/// The app's own Vite binary and config, if it has them (previews need its toolchain).
pub fn preview_support(app_dir: &Path) -> Result<(PathBuf, PathBuf), String> {
    let vite = app_dir.join("node_modules/.bin/vite");
    let config = ["vite.config.ts", "vite.config.mts", "vite.config.js", "vite.config.mjs"]
        .iter()
        .map(|c| app_dir.join(c))
        .find(|p| p.is_file());
    match (config, vite.exists()) {
        (Some(c), true) => Ok((vite, c)),
        (Some(_), false) => Err("dependencies aren't installed (no node_modules/.bin/vite): run the package manager's install in this app first".into()),
        (None, _) => Err("live previews need a Vite app (vite.config.*) for now; for Next.js and others, use Storybook".into()),
    }
}

/// Writes the gallery harness into `<app>/node_modules/.gittem/preview` (outside the repo's tracked
/// files) and returns its folder. It imports the app's global CSS and every listed component.
pub fn write_harness(app_dir: &Path, app: &App, port: u16) -> anyhow::Result<PathBuf> {
    let app_dir = &std::fs::canonicalize(app_dir)?;
    let (_, config) = preview_support(app_dir).map_err(|e| anyhow::anyhow!(e))?;
    let dir = app_dir.join("node_modules/.gittem/preview");
    std::fs::create_dir_all(&dir)?;
    let abs = |p: &str| app_dir.join(p).to_string_lossy().replace('\\', "/");
    let js = |s: &str| serde_json::to_string(s).unwrap_or_default();
    let mut comps = String::from("// Generated by gittem: the components to preview.\n");
    if let Some(css) = &app.css {
        // The harness lives in node_modules, which Tailwind never scans: point it at the app's sources.
        // Tailwind resolves @source relative to this file (absolute paths are not honored): the
        // harness is always <app>/node_modules/.gittem/preview, three levels below the app.
        let src = if app_dir.join("src").is_dir() { "../../../src" } else { "../../.." };
        std::fs::write(
            dir.join("preview.css"),
            format!("@import {};\n@source {};\n", js(&format!("../../../{css}")), js(src)),
        )?;
        comps.push_str("import \"./preview.css\"\n");
    }
    let mut entries = Vec::new();
    for (i, c) in app.components.iter().enumerate() {
        comps.push_str(&format!("import * as M{i} from {}\n", js(&abs(&c.path))));
        entries.push(format!(
            "  {{ name: {}, path: {}, kind: {}, parts: {}, variants: {}, mod: M{i} }}",
            js(&c.name),
            js(&c.path),
            js(c.kind),
            serde_json::to_string(&c.parts)?,
            serde_json::to_string(&c.variants)?
        ));
    }
    comps.push_str("\nexport type Entry = { name: string; path: string; kind: string; parts: string[]; variants: { name: string; options: string[]; default: string | null }[]; mod: unknown }\n");
    comps.push_str(&format!("export const COMPONENTS: Entry[] = [\n{}\n]\n", entries.join(",\n")));
    std::fs::write(dir.join("components.ts"), comps)?;
    std::fs::write(dir.join("gallery.tsx"), GALLERY)?;
    std::fs::write(
        dir.join("index.html"),
        "<!doctype html>\n<html lang=\"en\">\n<head><meta charset=\"UTF-8\" /><meta name=\"viewport\" content=\"width=device-width, initial-scale=1.0\" /><title>Components · gittem</title></head>\n<body><div id=\"root\"></div><script type=\"module\" src=\"./gallery.tsx\"></script></body>\n</html>\n",
    )?;
    // The app's own config (aliases, plugins, Tailwind), rooted at the harness and allowed to read the app.
    let cfg = format!(
        "// Generated by gittem.\nimport {{ mergeConfig }} from \"vite\"\nimport base from {cfg}\n\nconst b = typeof base === \"function\" ? await base({{ command: \"serve\", mode: \"development\" }}) : base\nexport default mergeConfig(b, {{\n  root: {root},\n  base: \"/\",\n  logLevel: \"warn\",\n  clearScreen: false,\n  server: {{ host: \"127.0.0.1\", port: {port}, strictPort: true, open: false, fs: {{ allow: [{app}] }}, cors: true }},\n}})\n",
        cfg = js(&config.to_string_lossy()),
        root = js(&dir.to_string_lossy()),
        app = js(&app_dir.to_string_lossy()),
    );
    std::fs::write(dir.join("vite.config.mjs"), cfg)?;
    Ok(dir)
}

/// Starts the app's Vite on the harness (cwd = the app, so Tailwind scans the app's sources).
pub fn spawn_preview(app_dir: &Path, harness: &Path) -> anyhow::Result<tokio::process::Child> {
    let app_dir = &std::fs::canonicalize(app_dir)?;
    let (vite, _) = preview_support(app_dir).map_err(|e| anyhow::anyhow!(e))?;
    let child = tokio::process::Command::new(vite)
        .arg("--config")
        .arg(harness.join("vite.config.mjs"))
        .current_dir(app_dir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    Ok(child)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_cva_variants() {
        let src = r#"const buttonVariants = cva("inline-flex [&_svg]:size-4", {
    variants: {
      variant: { default: "bg-primary", outline: "border {x}", "icon-xs": 'a' },
      size: {
        default: "h-8",
        sm: "h-7",
      },
    },
    defaultVariants: { variant: "default", size: "sm" },
  })
function Button() {}
function ButtonGroup() {}
export { Button, ButtonGroup, buttonVariants }"#;
        let g = cva_variants(src);
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].name, "variant");
        assert_eq!(g[0].options, vec!["default", "outline", "icon-xs"]);
        assert_eq!(g[1].options, vec!["default", "sm"]);
        assert_eq!(g[1].default.as_deref(), Some("sm"));
        assert_eq!(exported_components(src), vec!["Button", "ButtonGroup"]);
    }

    #[test]
    fn reads_css_tokens() {
        let css = "@import \"tailwindcss\";\n@theme inline {\n  --color-primary: var(--primary);\n  --radius-lg: var(--radius);\n  --font-sans: 'Geist Variable', sans-serif;\n}\n:root {\n  --primary: oklch(0.2 0 0);\n  --radius: 0.625rem;\n}\n.dark {\n  --primary: oklch(0.9 0 0);\n}\n@layer base { * { @apply border-border; } }";
        let mut t = Vec::new();
        css_tokens(css, "index.css", &mut t);
        let get = |n: &str| t.iter().find(|x| x.name == n).unwrap();
        assert_eq!(get("--primary").kind, "color");
        assert_eq!(get("--primary").light.as_deref(), Some("oklch(0.2 0 0)"));
        assert_eq!(get("--primary").dark.as_deref(), Some("oklch(0.9 0 0)"));
        assert_eq!(get("--radius-lg").kind, "radius");
        assert_eq!(get("--font-sans").kind, "font");
        assert_eq!(get("--color-primary").kind, "color");
    }
}

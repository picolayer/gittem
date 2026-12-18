//! Design systems: what a project's UI is built from, so agents reuse it instead of inventing.
//!
//! Per web app (a package.json with React, Vue, Svelte or Solid): the shadcn `components.json`,
//! design tokens from CSS (`@theme`, `:root` and `.dark` custom properties) and W3C token files
//! (`*.tokens.json`), the component inventory (exported components, their `cva` variants,
//! Storybook stories), and written guidance (DESIGN.md). From that, a DESIGN.md for agents and
//! checks that keep changes on the system (no hard-coded colors, use the shared components).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::paths::rel;
use serde::Serialize;
use serde_json::Value;

mod components;
mod guidance;
mod preview;
mod tokens;

pub use components::cva_variants;
use components::exported_components;
pub use guidance::{guide, suggested_checks};
pub use preview::{preview_support, spawn_preview, write_harness};
use tokens::{css_tokens, w3c_tokens};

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
        if let Some(v) = &t.light
            && let Some(first) = v.split(',').next()
        {
            let f = first.trim().trim_matches(['"', '\'']).to_string();
            if !f.starts_with("var(")
                && !f.is_empty()
                && !["ui-sans-serif", "ui-monospace", "system-ui", "sans-serif", "monospace"].contains(&f.as_str())
            {
                fonts.insert(f);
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

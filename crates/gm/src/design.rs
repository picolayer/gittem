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
use tokens::{css_tokens, theme_tokens, w3c_tokens};

/// Theme modules read for tokens, at most this many tokens per app.
const MAX_THEME_TOKENS: usize = 400;
/// Component libraries that keep their theme in code (a theme object), not in CSS.
const THEME_IN_CODE: &[&str] = &["MUI", "Chakra UI", "Mantine", "Ant Design", "styled-components", "Emotion", "HeroUI"];

/// `design:` in .gittem/project.yaml: where an app's own system is when the usual places miss it.
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Folders of an app's own primitives (its wrappers around the component library), repo-relative.
    /// Default: `components/ui`, `components/core`, `ui` or `components/primitives` in the app (or its `src`).
    pub primitives: Vec<String>,
    /// Theme modules or folders whose literal values are the tokens (a `createTheme` file, a map of
    /// brand colors), repo-relative. Default: the app's theme file and the other modules in its folder.
    pub theme: Vec<String>,
}

#[derive(serde::Deserialize, Default)]
struct ProjectFile {
    #[serde(default)]
    design: Option<Settings>,
}

pub fn settings(root: &Path) -> Settings {
    let y = std::fs::read_to_string(root.join(".gittem/project.yaml")).unwrap_or_default();
    serde_yaml_ng::from_str::<ProjectFile>(&y).ok().and_then(|f| f.design).unwrap_or_default()
}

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
    /// Why the app has no tokens listed, when its library keeps them somewhere gittem didn't read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tokens_note: Option<String>,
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
    let set = settings(root);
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
        apps.push(read_app(root, dir, &pkg, framework, bundler, &set));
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

fn read_app(
    root: &Path,
    dir: &Path,
    pkg: &Value,
    framework: &'static str,
    bundler: &'static str,
    set: &Settings,
) -> App {
    let shadcn: Option<Value> =
        std::fs::read_to_string(dir.join("components.json")).ok().and_then(|t| serde_json::from_str(&t).ok());
    let base = if dir.join("src").is_dir() { "src/" } else { "" };
    // A setting's paths that are in this app, relative to it.
    let in_app = |paths: &[String]| -> Vec<String> {
        paths
            .iter()
            .filter_map(|p| {
                let full = root.join(p.trim_matches('/'));
                full.strip_prefix(dir).ok().map(|r| r.to_string_lossy().replace('\\', "/"))
            })
            .filter(|r| !r.is_empty() && dir.join(r).exists())
            .collect()
    };
    // The folder set in project.yaml, the shadcn ui alias (@/components/ui), else the usual places.
    let ui_dir = in_app(&set.primitives)
        .into_iter()
        .next()
        .or_else(|| {
            shadcn
                .as_ref()
                .and_then(|s| s["aliases"]["ui"].as_str())
                .map(|a| format!("{base}{}", a.trim_start_matches("@/").trim_start_matches("~/")))
        })
        .or_else(|| {
            [
                "src/components/ui",
                "components/ui",
                "src/ui",
                "src/components/primitives",
                "src/components/core",
                "components/core",
            ]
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
    let configured_theme = in_app(&set.theme);
    let theme_file = configured_theme.iter().find(|f| dir.join(f).is_file()).cloned().or_else(|| {
        [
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
        .map(|f| f.to_string())
    });
    // Tokens a theme in code writes as literals: the configured modules, else the theme file and
    // the other modules of its folder (a theme/ folder of palettes).
    let mut files: Vec<PathBuf> = if !configured_theme.is_empty() {
        configured_theme
            .iter()
            .map(|f| dir.join(f))
            .flat_map(|p| if p.is_dir() { modules_in(&p) } else { vec![p] })
            .collect()
    } else if let Some(t) = &theme_file {
        let p = dir.join(t);
        let folder = p
            .parent()
            .filter(|d| d.file_name().is_some_and(|n| matches!(n.to_str(), Some("theme" | "themes" | "styles"))));
        let mut v = vec![p.clone()];
        v.extend(folder.map(modules_in).unwrap_or_default());
        v
    } else {
        Vec::new()
    };
    let mut seen_file = BTreeSet::new();
    files.retain(|f| seen_file.insert(f.clone()));
    for f in files {
        if tokens.len() >= MAX_THEME_TOKENS {
            break;
        }
        if let Ok(t) = std::fs::read_to_string(&f) {
            let mut found = Vec::new();
            theme_tokens(&t, &rel(dir, &f), &mut found, MAX_THEME_TOKENS - tokens.len());
            // A later module may repeat a name: keep the first.
            for t in found {
                if !tokens.iter().any(|x| x.name == t.name) {
                    tokens.push(t);
                }
            }
        }
    }
    let tokens_note = (tokens.is_empty())
        .then(|| libraries.iter().find(|l| THEME_IN_CODE.contains(&l.as_str())))
        .flatten()
        .map(|lib| match &theme_file {
            Some(t) => format!(
                "unsupported design system: {lib} keeps its tokens in code, and `{t}` has no literal colors, radii or fonts; name the modules that do in .gittem/project.yaml (design.theme)"
            ),
            None => format!(
                "unsupported design system: {lib} keeps its tokens in code, and no theme module was found; name it in .gittem/project.yaml (design.theme)"
            ),
        });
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
        tokens_note,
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

/// The JS/TS modules of a folder (not tests or stories), sorted.
fn modules_in(folder: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|x| {
            let n = x.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            [".ts", ".tsx", ".js", ".mjs"].iter().any(|e| n.ends_with(e))
                && !n.ends_with(".d.ts")
                && !n.contains(".test.")
                && !n.contains(".spec.")
                && !n.contains(".stories.")
        })
        .collect();
    v.sort();
    v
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

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, files: &[(&str, &str)]) {
        for (p, body) in files {
            let f = root.join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, body).unwrap();
        }
    }

    /// An MUI app: tokens from its createTheme module and the palettes beside it, primitives from
    /// its core wrappers; one whose theme has no literal values says it isn't supported, not 0.
    #[test]
    fn mui_apps_have_tokens_and_primitives() {
        let t = std::env::temp_dir().join(format!("gm-design-{}", uuid::Uuid::new_v4().simple()));
        let pkg = r#"{"name": "NAME", "dependencies": {"react": "19", "next": "16", "@mui/material": "7", "@emotion/react": "11"}}"#;
        write(
            &t,
            &[
                ("console/package.json", &pkg.replace("NAME", "console")),
                (
                    "console/src/theme/theme.ts",
                    "import { createTheme } from '@mui/material/styles';\nexport const theme = createTheme({ shape: { borderRadius: 6 }, palette: { primary: { main: '#0055aa' } } });\n",
                ),
                ("console/src/theme/brand.ts", "export const BRAND = { ink: '#101820', paper: '#fafafa' };\n"),
                ("console/src/theme/brand.test.ts", "const x = { bad: '#ff0000' };\n"),
                (
                    "console/src/components/core/AppButton.tsx",
                    "import Button from '@mui/material/Button';\nexport function AppButton() { return <Button />; }\n",
                ),
                (
                    "console/src/components/Toolbar.tsx",
                    "import { AppButton } from './core/AppButton';\nexport function Toolbar() { return <AppButton />; }\n",
                ),
                ("kiosk/package.json", &pkg.replace("NAME", "kiosk")),
                ("kiosk/src/theme.ts", "import { build } from './palette';\nexport const theme = build(mode);\n"),
                ("kiosk/src/kit/KioskCard.tsx", "export function KioskCard() { return <div />; }\n"),
                ("kiosk/src/components/Screen.tsx", "export function Screen() { return <div />; }\n"),
            ],
        );
        let ds = detect(&t);
        let app = |r: &str| ds.apps.iter().find(|a| a.root == r).unwrap();
        let console = app("console");
        assert_eq!(console.ui_dir.as_deref(), Some("src/components/core"));
        assert!(console.components.iter().any(|c| c.name == "AppButton" && c.kind == "primitive"));
        let names: Vec<&str> = console.tokens.iter().map(|t| t.name.as_str()).collect();
        assert!(names.contains(&"palette.primary.main") && names.contains(&"BRAND.ink"), "{names:?}");
        assert!(names.contains(&"shape.borderRadius"), "{names:?}");
        assert!(!names.contains(&"bad"), "tests aren't the theme: {names:?}");
        assert!(console.tokens_note.is_none());
        let kiosk = app("kiosk");
        assert!(kiosk.tokens.is_empty());
        assert!(kiosk.tokens_note.as_deref().is_some_and(|n| n.starts_with("unsupported design system: MUI")));
        // project.yaml names the kit folder and the palette module.
        write(
            &t,
            &[
                (".gittem/project.yaml", "design:\n  primitives: [kiosk/src/kit]\n  theme: [kiosk/src/palette.ts]\n"),
                (
                    "kiosk/src/palette.ts",
                    "export const build = (m) => ({ palette: { primary: { main: '#336699' } } });\n",
                ),
            ],
        );
        let ds = detect(&t);
        let kiosk = ds.apps.iter().find(|a| a.root == "kiosk").unwrap();
        assert_eq!(kiosk.ui_dir.as_deref(), Some("src/kit"));
        assert!(kiosk.components.iter().any(|c| c.name == "KioskCard" && c.kind == "primitive"));
        assert_eq!(kiosk.tokens.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), vec!["palette.primary.main"]);
        assert!(kiosk.tokens_note.is_none());
        std::fs::remove_dir_all(&t).ok();
    }
}

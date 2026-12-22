/** Languages with a colour of their own: `--lang-*` in index.css. */
const COLORED = new Set([
  "rust",
  "python",
  "typescript",
  "tsx",
  "javascript",
  "jsx",
  "go",
  "csharp",
  "java",
  "kotlin",
  "ruby",
  "php",
  "c",
  "toml",
  "markdown",
])

export function langColor(lang: string): string {
  return `var(--lang-${COLORED.has(lang) ? lang : "markdown"})`
}

export const LANG_LABELS: Record<string, string> = {
  rust: "Rust",
  python: "Python",
  typescript: "TypeScript",
  tsx: "TSX",
  javascript: "JavaScript",
  go: "Go",
  csharp: "C#",
  java: "Java",
  kotlin: "Kotlin",
  ruby: "Ruby",
  php: "PHP",
  c: "C",
}

export function langLabel(lang: string) {
  return LANG_LABELS[lang] ?? lang
}

const LANG_SHORT: Record<string, string> = {
  rust: "rs",
  python: "py",
  typescript: "ts",
  javascript: "js",
  csharp: "cs",
  kotlin: "kt",
  ruby: "rb",
  markdown: "md",
}

/** A language in two or three letters, where there's no room for its name. */
export const langShort = (lang: string) => LANG_SHORT[lang] ?? lang

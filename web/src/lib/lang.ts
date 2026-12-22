// Muted language hues (low chroma) so the code graph stays calm next to the monochrome UI.
export const LANG_COLORS: Record<string, string> = {
  rust: "oklch(0.7 0.07 45)",
  python: "oklch(0.68 0.06 245)",
  typescript: "oklch(0.66 0.06 255)",
  tsx: "oklch(0.72 0.05 220)",
  javascript: "oklch(0.8 0.07 95)",
  jsx: "oklch(0.82 0.06 95)",
  go: "oklch(0.74 0.06 205)",
  csharp: "oklch(0.66 0.07 150)",
  java: "oklch(0.7 0.07 25)",
  kotlin: "oklch(0.66 0.07 300)",
  ruby: "oklch(0.62 0.08 15)",
  php: "oklch(0.64 0.05 275)",
  c: "oklch(0.64 0.02 240)",
  toml: "oklch(0.66 0.02 300)",
  markdown: "oklch(0.66 0 0)",
}

export function langColor(lang: string): string {
  return LANG_COLORS[lang] ?? "oklch(0.66 0 0)"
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

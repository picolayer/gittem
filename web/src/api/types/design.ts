// The design system (/api/design). Shapes from docs/reference/api.md.

export interface DesignToken {
  name: string
  kind: "color" | "radius" | "font" | "shadow" | "spacing" | "other"
  light: string | null
  dark: string | null
  source: string
}

export interface DesignVariantGroup {
  name: string
  options: string[]
  default: string | null
}

export interface DesignComponent {
  name: string
  path: string
  kind: "primitive" | "composite"
  parts: string[]
  variants: DesignVariantGroup[]
  stories: [string, string[]] | null
  used_by: number
}

export interface DesignApp {
  root: string
  name: string | null
  framework: string
  bundler: string
  shadcn: Record<string, unknown> | null
  css: string | null
  icon_library: string | null
  fonts: string[]
  tokens: DesignToken[]
  components: DesignComponent[]
  ui_dir: string | null
  libraries: string[]
  theme_file: string | null
  /** Why no tokens are listed, when the app's library keeps its theme in code. */
  tokens_note?: string
  guidance: string[]
  storybook: boolean
  /** Why live previews can't run for this app (null: they can). */
  preview_blocker: string | null
  /** Set while the hub serves this app's live gallery. */
  preview_url: string | null
  /** Where components drift from the system. */
  issues: DesignIssue[]
}

export type DesignIssueKind =
  | "duplicate"
  | "merge"
  | "family"
  | "bypass"
  | "hardcoded"
  | "inline"
  | "unused"

export interface DesignIssue {
  kind: DesignIssueKind
  severity: "high" | "medium" | "low"
  title: string
  detail: string
  suggestion: string
  items: {
    name: string | null
    path: string
    used_by: number | null
    note: string | null
  }[]
  /** Things affected, when more than the items listed. */
  count: number
}

export interface DesignSystem {
  apps: DesignApp[]
  guidance: string[]
  duration_ms: number
}

export interface DesignGuide {
  markdown: string
  checks: string
  existing: "generated" | "custom" | null
}

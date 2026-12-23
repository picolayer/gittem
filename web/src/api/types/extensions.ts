/** A repository's extensions (/api/extensions). */

export interface ExtensionPermission {
  kind: "network" | "repo" | "secrets" | "events"
  asks: string
  /** Whether gittem holds the extension to it. */
  enforced: boolean
  note: string
}

export interface ExtensionTool {
  name: string
  description: string | null
  /** An agent's call waits for a person. */
  approval: boolean
}

export type ExtensionProcess =
  | { state: "stopped" }
  | { state: "starting" }
  | { state: "running"; pid: number | null; seconds: number }
  | { state: "crashed"; error: string; crashes: number }

/** What the version in the checkout changes against the one a person trusted. */
export interface ExtensionChanges {
  manifest: { what: string; before: string; after: string }[]
  added: string[]
  changed: string[]
  removed: string[]
}

/** Null fields: the manifest has problems, so gittem can't say. */
export interface Extension {
  id: string
  state: "trusted" | "changed" | "new" | "invalid"
  version: string | null
  description: string | null
  hash: string | null
  /** False: only on the default branch, not in this checkout. */
  in_checkout: boolean
  problems: { field: string; problem: string }[] | null
  warnings: string[] | null
  command: string | null
  build: string[] | null
  files: number | null
  permissions: ExtensionPermission[] | null
  hooks: { on: string; tool: string }[] | null
  approval: string[] | null
  changes: ExtensionChanges | null
  trusted_at: number | null
  /** The version that runs, if any does. */
  runs: {
    version: string
    hash: string
    from: "checkout" | "merged"
  } | null
  process: ExtensionProcess | null
  /** Null until it has started once. */
  tools: ExtensionTool[] | null
}

export interface ExtensionsView {
  extensions: Extension[]
  /** What isn't enforced yet, in a sentence. */
  note: string
}

/** A call of an extension's tool, or a person's `trust` or `untrust` (/api/extensions/log). */
export interface ExtensionLogEntry {
  at: number
  /** `you`, `agent:<name>` or `event:<name>` for a hook. */
  who: string
  extension: string
  version: string
  action: string
  /** Names of the arguments, never their values. */
  args: string[]
  outcome: string
  ms: number
}

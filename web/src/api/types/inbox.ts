// What needs the person (/api/inbox). Shapes from docs/reference/api.md.

export type InboxKind =
  | "secret_approval"
  | "service_died"
  | "disk"
  | "ci_failed"
  | "review"
  | "conflict"
  | "ready_to_merge"
  | "node_offline"
  | "message"
  | "left_behind"
  | "credential"
  | "feedback"

export type InboxPriority = "urgent" | "normal" | "low"
export type InboxState = "open" | "snoozed" | "done"

export interface InboxItem {
  id: string
  kind: InboxKind
  priority: InboxPriority
  /** None for what isn't one project's: a node, a message. */
  project: string | null
  title: string
  detail: string
  /** The page of this GUI that handles it. */
  link: string
  /** Where it is on GitHub. */
  url: string | null
  branches: string[]
  at: number
  /** When it last had news. */
  changed_at: number
  read: boolean
  snoozed_until: number | null
  done_at: number | null
  /** When its cause was gone: it closes by itself. */
  closed_at: number | null
  state: InboxState
}

export type InboxAction = "read" | "done" | "snooze" | "reopen"

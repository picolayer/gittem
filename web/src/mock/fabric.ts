// Sample data for the device-fabric controls that are not built yet.

export const PLACEMENT_POLICY = [
  {
    rank: 1,
    rule: "Prefer always-on nodes",
    detail:
      "mac-mini first: free, idle and logged in to your Claude subscription",
    kind: "desktop",
  },
  {
    rank: 2,
    rule: "Fall back to cloud",
    detail: "Burst to a cloud node when owned hardware is busy or asleep",
    kind: "cloud",
  },
  {
    rank: 3,
    rule: "Laptop for interactive work only",
    detail: "Never place background jobs on a node running on battery",
    kind: "laptop",
  },
  {
    rank: 4,
    rule: "Keep secrets on owned hardware",
    detail: "Jobs that read prod credentials never leave nodes labelled owned",
    kind: "server",
  },
] as const

export const CACHE_PEER = {
  hitRate: 0.87,
  served: "41.2 GB",
  saved: "3h 12m",
  entries: 18_420,
  peers: ["mac-mini", "cloud-1"],
}

export const FOLLOW_ME = [
  {
    session: "claude-impl · orders refund flow",
    from: "sam-mbp",
    to: "mac-mini",
    when: "lid closed 14m ago",
  },
]

export type CleanupKind =
  "snapshots" | "workspaces" | "build-cache" | "node_modules" | "docker"

export interface CleanupItem {
  kind: CleanupKind
  what: string
  detail: string
  size_mb: number
}

/** Per-node cleanup suggestions. Sizes are sample data; live per-node totals come from the hub. */
export const DISK_CLEANUP: {
  node: string
  kind: "laptop" | "desktop" | "server" | "cloud"
  items: CleanupItem[]
}[] = [
  {
    node: "mac-mini",
    kind: "desktop",
    items: [
      {
        kind: "snapshots",
        what: "Stale repo snapshots",
        detail: "acme/api · 11 snapshots beyond the last 3",
        size_mb: 6_840,
      },
      {
        kind: "workspaces",
        what: "Idle agent workspaces",
        detail: "int-133, int-137-b · idle 9 and 21 days",
        size_mb: 4_310,
      },
      {
        kind: "build-cache",
        what: "Rust target/ dirs",
        detail: "3 workspaces · debug + release artifacts",
        size_mb: 18_200,
      },
      {
        kind: "docker",
        what: "Docker images",
        detail: "postgres:16, stripe-mock (old), 14 dangling layers",
        size_mb: 7_650,
      },
    ],
  },
  {
    node: "sam-mbp",
    kind: "laptop",
    items: [
      {
        kind: "node_modules",
        what: "node_modules",
        detail: "admin/, 4 old preview worktrees",
        size_mb: 3_920,
      },
      {
        kind: "build-cache",
        what: "Rust target/ dirs",
        detail: "int-139 worktree · merged 6 days ago",
        size_mb: 9_480,
      },
      {
        kind: "snapshots",
        what: "Stale repo snapshots",
        detail: "acme/web · 5 snapshots beyond the last 3",
        size_mb: 1_210,
      },
    ],
  },
  {
    node: "cloud-1",
    kind: "cloud",
    items: [
      {
        kind: "workspaces",
        what: "Finished job workspaces",
        detail: "38 job sandboxes from merged intents",
        size_mb: 12_600,
      },
      {
        kind: "docker",
        what: "Docker images",
        detail: "unused base images after env.yaml bump",
        size_mb: 5_340,
      },
    ],
  },
]

export const CLEANUP_POLICY = [
  {
    rule: "Keep the last 3 snapshots per repo",
    detail: "Older snapshots are pruned; pinned snapshots are kept",
    guard: false,
  },
  {
    rule: "Delete workspaces idle > 7 days",
    detail: "Only after the intent is merged, closed or rolled back",
    guard: false,
  },
  {
    rule: "Cap build cache at 20 GB per node",
    detail:
      "target/, node_modules, .venv, pnpm store · LRU eviction, peers keep hot entries",
    guard: false,
  },
  {
    rule: "Prune Docker images not in env.yaml",
    detail: "Dangling layers and images no job referenced in 14 days",
    guard: false,
  },
  {
    rule: "Never touch user checkouts",
    detail:
      "Directories passed as --workdir and anything outside ~/.gittem are read-only to cleanup",
    guard: true,
  },
]

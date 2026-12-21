// Teammates, their hubs, messages, tasks and the shared cache (/api/team). Shapes from docs/reference/api.md.

export interface TeamWork {
  repo: string
  project: string
  branch: string | null
  pr: number | null
  agent: string | null
  active: boolean
  ahead: number
  changed: number
  paths: string[]
  last_activity: number | null
}

export interface TeamPeer {
  id: string
  short: string
  user: string
  hub_name: string
  url: string
  online: boolean
  last_seen: number | null
  error: string | null
  trust_builds: boolean
  introduced_by: string | null
  work: TeamWork[]
}

export interface CacheStats {
  local_hits: number
  peer_hits: number
  misses: number
  puts: number
  refused: number
  bytes_from_peers: number
  by_peer: { user: string; hits: number; bytes: number }[]
  entries: number
  bytes: number
  parse_packs: {
    repo: string
    from: string
    parses: number
    bytes: number
    ms: number
    at: number
  }[]
}

export interface TeamOverview {
  me: {
    id: string
    short: string
    user: string
    hub_name: string
    url: string | null
    work: TeamWork[]
  }
  peers: TeamPeer[]
  settings: { share_paths: boolean; private_repos: string[] }
  version: number
  cache: CacheStats
}

export interface TeamActor {
  user: string
  agent: string | null
  branch: string | null
}

/** Where a message, task or lease came from: a teammate's hub on another machine (`team`), a hub on this machine (`local`: a test or a demo), a demo hub, this hub (`me`), or a hub this one doesn't know. */
export interface TeamSource {
  kind: "team" | "local" | "demo" | "me" | "unknown"
  hub?: string | null
  hub_name?: string | null
}

export interface TeamMessage {
  id: string
  n: number
  kind: "msg"
  at: number
  user: string
  mine: boolean
  from: TeamActor
  to: string | null
  re: string | null
  text: string
  unread: boolean
  repo: string | null
  source?: TeamSource
}

export interface TeamTask {
  id: string
  repo: string | null
  title: string
  text: string
  paths: string[]
  by: TeamActor
  by_user: string
  at: number
  status: "open" | "doing" | "blocked" | "done"
  claimed_by: TeamActor | null
  claimed_at: number | null
  lost_claims: TeamActor[]
  updated_at: number
  notes: { by: TeamActor; at: number; text: string; status: string | null }[]
  mine: boolean
  source?: TeamSource
}

export interface TeamLease {
  id: string
  repo: string | null
  paths: string[]
  by: TeamActor
  mine: boolean
  text: string
  at: number
  expires_at: number
  source?: TeamSource
}

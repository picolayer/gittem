// Deployable units and the services the hub runs locally (/api/topology, /api/local-services). Shapes from docs/reference/api.md.

export type UnitKind =
  | "service"
  | "web-app"
  | "mobile-app"
  | "desktop-app"
  | "lambda"
  | "job"
  | "tool"
  | "database"
  | "cache"
  | "queue"
  | "container"

/** A deployable unit: a service, app, lambda, job, tool or infrastructure container. */
export interface ServiceUnit {
  id: string
  name: string
  kind: UnitKind
  runtime: string | null
  /** Folder the unit owns ("" = repo root); a lambda's handler file. */
  root: string
  entry: string
  /** docker, elastic-beanstalk, compose, lambda, vercel, image:<name> */
  deploy: string[]
  trigger: string | null
  group: string | null
  files: number
  /** GraphQL fields and HTTP routes it provides. */
  provides: number
}

export interface ServiceLink {
  from: string
  to: string
  kind: "api" | "depends_on" | "env"
  count: number
  via: string[]
}

export interface Topology {
  units: ServiceUnit[]
  links: ServiceLink[]
  stats: Record<string, number>
  duration_ms: number
}

/** A local service's state (`gittem.toml`, run by the hub). */
export interface LocalServiceStatus {
  name: string
  checkout: string
  state:
    | "stopped"
    | "starting"
    | "running"
    | "ready"
    | "stopping"
    | "restarting"
    | "exited"
    | "failed"
  pid: number | null
  started_at: number | null
  ready_at: number | null
  ended_at: number | null
  exit_code: number | null
  /** Who started it: an agent's name; null: a person. */
  agent: string | null
  stage: string | null
  port: number | null
  log_lines: number
  /** Times it was started again after ending on its own, in the current run of crashes. */
  restarts?: number
}

export interface LocalServiceDef {
  run: string
  cwd?: string
  stage?: string
  port?: number
  env?: Record<string, string>
  depends_on?: string[]
  description?: string
  restart?: "on-failure" | "always" | "no"
}

export interface LocalServicesView {
  checkout: string
  file: string
  configured: boolean
  error: string | null
  services: {
    name: string
    def: LocalServiceDef
    status: LocalServiceStatus
  }[]
  /** Running, or failed, in the project's other checkouts. */
  elsewhere: LocalServiceStatus[]
}

export interface LocalServiceLine {
  seq: number
  at: number
  stream: "stdout" | "stderr" | "system"
  text: string
}

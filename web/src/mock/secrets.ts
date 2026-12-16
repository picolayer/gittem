// Sample data for environment and secrets management. Values are never part of this data.

export type EnvName = "dev" | "preview" | "staging" | "prod"

export const ENV_NAMES: EnvName[] = ["dev", "preview", "staging", "prod"]

export interface EnvVar {
  key: string
  secret: boolean
  /** Which environments define it. Plain config shows a value; secrets never do. */
  envs: Partial<Record<EnvName, string>>
  source: string
  access: string[]
  rotated?: string
  rotateDue?: string
  drift?: string
}

export const ENV_VARS: EnvVar[] = [
  {
    key: "DATABASE_URL",
    secret: true,
    envs: { dev: "•", preview: "•", staging: "•", prod: "•" },
    source: "Vault (dynamic creds)",
    access: ["jobs: test, e2e", "nodes: owned", "agents: brokered"],
    rotated: "leased per job",
  },
  {
    key: "STRIPE_KEY",
    secret: true,
    envs: { dev: "•", preview: "•", staging: "•", prod: "•" },
    source: "AWS Secrets Manager",
    access: ["payments service", "jobs: e2e (test key)", "agents: brokered"],
    rotated: "84 days ago",
    rotateDue: "due in 6 days",
    drift: "prod value differs between Vercel and AWS Secrets Manager",
  },
  {
    key: "SENTRY_DSN",
    secret: true,
    envs: { preview: "•", staging: "•", prod: "•" },
    source: "Doppler",
    access: ["all services"],
    rotated: "1y ago",
  },
  {
    key: "LINEAR_API_TOKEN",
    secret: true,
    envs: { dev: "•", prod: "•" },
    source: "1Password",
    access: ["security-reviewer (brokered)", "bench-bot (brokered)"],
    rotated: "12 days ago",
  },
  {
    key: "ORDERS_RATE_LIMIT_PER_MIN",
    secret: false,
    envs: { dev: "10000", preview: "600", staging: "600", prod: "600" },
    source: "gittem",
    access: ["orders service"],
  },
  {
    key: "FEATURE_PARTIAL_REFUNDS",
    secret: false,
    envs: { dev: "true", preview: "true", staging: "true", prod: "false" },
    source: "gittem",
    access: ["payments service", "admin"],
  },
  {
    key: "CLOUDFLARE_API_TOKEN",
    secret: true,
    envs: { preview: "•", prod: "•" },
    source: "AWS Secrets Manager",
    access: ["deploy jobs only", "nodes: cloud-1"],
    rotated: "31 days ago",
  },
]

export interface SecretSync {
  system: string
  mono: string
  color: string
  envs: string
  direction: "pull" | "push" | "two-way"
  lastSync: string
  status: "in sync" | "drift" | "error"
  keys: number
}

export const SECRET_SYNCS: SecretSync[] = [
  {
    system: "AWS Secrets Manager",
    mono: "AW",
    color: "#ff9900",
    envs: "staging, prod",
    direction: "two-way",
    lastSync: "2m ago",
    status: "drift",
    keys: 18,
  },
  {
    system: "HashiCorp Vault",
    mono: "Va",
    color: "#ffd814",
    envs: "all (dynamic DB creds)",
    direction: "pull",
    lastSync: "live",
    status: "in sync",
    keys: 4,
  },
  {
    system: "1Password",
    mono: "1P",
    color: "#3b82f6",
    envs: "dev",
    direction: "pull",
    lastSync: "14m ago",
    status: "in sync",
    keys: 9,
  },
  {
    system: "Doppler",
    mono: "Dp",
    color: "#a3a3ff",
    envs: "preview, staging",
    direction: "pull",
    lastSync: "5m ago",
    status: "in sync",
    keys: 12,
  },
  {
    system: "GCP Secret Manager",
    mono: "GC",
    color: "#4285f4",
    envs: "prod (ingest)",
    direction: "pull",
    lastSync: "1h ago",
    status: "error",
    keys: 3,
  },
  {
    system: "Vercel env",
    mono: "▲",
    color: "#f5f5f5",
    envs: "preview, prod",
    direction: "push",
    lastSync: "2m ago",
    status: "drift",
    keys: 11,
  },
  {
    system: "Cloudflare",
    mono: "CF",
    color: "#f38020",
    envs: "preview, prod",
    direction: "push",
    lastSync: "9m ago",
    status: "in sync",
    keys: 6,
  },
]

export const DRIFT_WARNINGS = [
  {
    key: "STRIPE_KEY",
    env: "prod",
    detail:
      "STRIPE_KEY differs between Vercel and AWS Secrets Manager. Last write: Vercel dashboard, 3h ago.",
  },
  {
    key: "SENTRY_ENV",
    env: "staging",
    detail:
      "Defined in Vercel env but missing from env.yaml. Will be removed on next push.",
  },
  {
    key: "INGEST_SA_KEY",
    env: "prod",
    detail:
      "GCP Secret Manager: permission denied for gittem-sync service account.",
  },
]

export const SECRET_AUDIT = [
  {
    at: "09:42",
    who: "claude-impl",
    kind: "agent",
    what: "used DATABASE_URL via broker for job e2e #318 on cloud-1",
    ok: true,
  },
  {
    at: "09:31",
    who: "security-reviewer",
    kind: "agent",
    what: "requested STRIPE_KEY (prod): denied, prod secrets need a human",
    ok: false,
  },
  {
    at: "08:58",
    who: "maria",
    kind: "human",
    what: "approved rotation plan for STRIPE_KEY",
    ok: true,
  },
  {
    at: "08:40",
    who: "gittem",
    kind: "gittem",
    what: "synced 18 keys from AWS Secrets Manager (1 drift)",
    ok: true,
  },
  {
    at: "Mon",
    who: "dana",
    kind: "human",
    what: "revealed FEATURE_PARTIAL_REFUNDS (config, not secret)",
    ok: true,
  },
]

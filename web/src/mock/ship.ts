export const ENVIRONMENTS = [
  {
    name: "int-142-a",
    intent: "INT-142",
    variant: "A",
    db: "neon: br-int-142-a (masked prod)",
    compute: "Vercel",
    url: "a-int-142.preview.acme.dev",
    status: "live",
    ttl: "expires in 3d",
  },
  {
    name: "int-142-b",
    intent: "INT-142",
    variant: "B",
    db: "neon: br-int-142-b (masked prod)",
    compute: "Vercel",
    url: "b-int-142.preview.acme.dev",
    status: "live",
    ttl: "expires in 3d",
  },
  {
    name: "int-142-c",
    intent: "INT-142",
    variant: "C",
    db: "neon: br-int-142-c (masked prod)",
    compute: "Cloudflare",
    url: "c-int-142.preview.acme.dev",
    status: "sleeping",
    ttl: "wakes on request",
  },
  {
    name: "int-139",
    intent: "INT-139",
    variant: "",
    db: "neon: br-int-139",
    compute: "Fly.io",
    url: "int-139.fly.acme.dev",
    status: "live",
    ttl: "expires in 1d",
  },
  {
    name: "int-145",
    intent: "INT-145",
    variant: "",
    db: "neon: br-int-145",
    compute: "cloud-1 (gittem node)",
    url: "—",
    status: "provisioning",
    ttl: "—",
  },
]

export const DEPLOYS = [
  {
    at: "09:20",
    env: "production",
    what: "INT-139 rate limiting · canary 25%",
    status: "progressing",
    detail: "error rate 0.08% · p99 142ms (gate: < 1%, < 250ms)",
  },
  {
    at: "08:40",
    env: "staging",
    what: "INT-139 rate limiting",
    status: "healthy",
    detail: "post-deploy checks passed",
  },
  {
    at: "Mon 16:02",
    env: "production",
    what: "INT-137 email redesign",
    status: "verified",
    detail: "48h with 0 new errors",
  },
  {
    at: "Sun 11:14",
    env: "production",
    what: "INT-133 invoice worker",
    status: "rolled back",
    detail:
      "auto-rollback: error rate 4.1% > 1% gate after 6 min. Branch main reset to 9f3c2a1; intent marked rolled back.",
  },
  {
    at: "Sun 11:08",
    env: "production",
    what: "INT-133 invoice worker",
    status: "deployed",
    detail: "Fly.io · 3 machines",
  },
]

export const OBS_ERROR = {
  title: "PoolTimedOut: timed out waiting for a database connection",
  source: "Sentry",
  events: 1284,
  users: 311,
  first: "Sun 11:09",
  last: "Sun 11:15",
  deploy: "INT-133 invoice worker",
  intent: "INT-133",
  frames: [
    {
      fn: "billing::invoice::render_pdf",
      path: "crates/billing/src/invoice.rs:88",
      inApp: true,
      symbol: true,
    },
    {
      fn: "billing::worker::run",
      path: "crates/billing/src/worker.rs:41",
      inApp: true,
      symbol: true,
    },
    {
      fn: "sqlx_core::pool::inner::acquire",
      path: "sqlx-core/src/pool/inner.rs:205",
      inApp: false,
      symbol: false,
    },
    {
      fn: "tokio::runtime::task::harness::poll",
      path: "tokio/src/runtime/task/harness.rs:151",
      inApp: false,
      symbol: false,
    },
  ],
}

export const OBS_LOGS = [
  {
    t: "11:09:02",
    lvl: "error",
    src: "BetterStack",
    msg: "billing-worker: pool timed out after 30s (active=50 idle=0)",
  },
  {
    t: "11:09:05",
    lvl: "warn",
    src: "BetterStack",
    msg: "api: /v1/orders p99 1.8s (SLO 300ms)",
  },
  {
    t: "11:14:40",
    lvl: "info",
    src: "gittem",
    msg: "deploy gate failed: error rate 4.1% > 1% → rolling back INT-133",
  },
  {
    t: "11:15:12",
    lvl: "info",
    src: "gittem",
    msg: "rollback complete; branch main reset to 9f3c2a1; lesson proposed (M-275)",
  },
]

export const UPTIME = [
  { name: "api.acme.dev", status: "up", uptime: "99.98%" },
  { name: "admin.acme.dev", status: "up", uptime: "99.99%" },
  { name: "webhooks.acme.dev", status: "degraded", uptime: "99.71%" },
]

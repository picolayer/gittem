export interface Integration {
  name: string
  category:
    | "Source & agents"
    | "Messaging & tracking"
    | "Observability"
    | "Hosting & data"
    | "Compute"
    | "Secrets & env"
    | "Specs"
  blurb: string
  stage1?: boolean
  connected?: boolean
  mono: string
  color: string
}

export const INTEGRATIONS: Integration[] = [
  {
    name: "GitHub",
    category: "Source & agents",
    blurb: "Mirror PRs, issues and checks. GitHub stays your remote.",
    stage1: true,
    connected: true,
    mono: "GH",
    color: "#e5e7eb",
  },
  {
    name: "Claude Code",
    category: "Source & agents",
    blurb: "Sessions, hooks and MCP: code graph, memory, jobs.",
    stage1: true,
    connected: true,
    mono: "CC",
    color: "#d97757",
  },
  {
    name: "Rex",
    category: "Source & agents",
    blurb: "Open any agent's terminal on any node from any device.",
    stage1: true,
    connected: true,
    mono: "Rx",
    color: "#a78bfa",
  },
  {
    name: "Codex",
    category: "Source & agents",
    blurb: "Run Codex sessions on fabric nodes with scoped creds.",
    mono: "Cx",
    color: "#10a37f",
  },
  {
    name: "T3 Code",
    category: "Source & agents",
    blurb: "Use gittem as the ADE backend for worktrees and review.",
    mono: "T3",
    color: "#f472b6",
  },
  {
    name: "Orca",
    category: "Source & agents",
    blurb: "Register Orca bots as gittem agents.",
    mono: "Or",
    color: "#38bdf8",
  },
  {
    name: "Slack",
    category: "Messaging & tracking",
    blurb: "Intents from threads, approvals and digests in channel.",
    mono: "Sl",
    color: "#e01e5a",
  },
  {
    name: "Linear",
    category: "Messaging & tracking",
    blurb: "Issues become intents; state syncs both ways.",
    mono: "Li",
    color: "#5e6ad2",
  },
  {
    name: "Sentry",
    category: "Observability",
    blurb: "Errors linked to symbols, intents and deploys.",
    mono: "Se",
    color: "#8d5bd6",
  },
  {
    name: "BetterStack",
    category: "Observability",
    blurb: "Logs, uptime and incidents in the agent loop.",
    mono: "BS",
    color: "#34d399",
  },
  {
    name: "Datadog",
    category: "Observability",
    blurb: "Traces and metrics as evidence and deploy gates.",
    mono: "Dd",
    color: "#7c3aed",
  },
  {
    name: "Vercel",
    category: "Hosting & data",
    blurb: "Preview per intent and variant; deploy-aware branches.",
    mono: "▲",
    color: "#f5f5f5",
  },
  {
    name: "Cloudflare",
    category: "Hosting & data",
    blurb: "Workers previews and production deploys.",
    mono: "CF",
    color: "#f38020",
  },
  {
    name: "Fly.io",
    category: "Hosting & data",
    blurb: "Machines per environment; auto-rollback.",
    mono: "Fl",
    color: "#a78bfa",
  },
  {
    name: "Neon",
    category: "Hosting & data",
    blurb: "Database branch per intent with masked prod data.",
    mono: "Ne",
    color: "#00e599",
  },
  {
    name: "boat",
    category: "Compute",
    blurb: "Fast CI runners, cache follows the job.",
    mono: "bo",
    color: "#60a5fa",
  },
  {
    name: "Blacksmith",
    category: "Compute",
    blurb: "Bare-metal CI runners via the compute broker.",
    mono: "Bk",
    color: "#f59e0b",
  },
  {
    name: "E2B",
    category: "Compute",
    blurb: "Agent sandboxes as ephemeral fabric nodes.",
    mono: "E2",
    color: "#fb923c",
  },
  {
    name: "Modal",
    category: "Compute",
    blurb: "GPU and burst compute for jobs and agents.",
    mono: "Mo",
    color: "#7fee64",
  },
  {
    name: "AWS Secrets Manager",
    category: "Secrets & env",
    blurb:
      "Two-way sync per environment; agents get brokered access, never values.",
    mono: "AW",
    color: "#ff9900",
  },
  {
    name: "HashiCorp Vault",
    category: "Secrets & env",
    blurb: "Dynamic database creds leased per job and revoked after.",
    mono: "Va",
    color: "#ffd814",
  },
  {
    name: "1Password",
    category: "Secrets & env",
    blurb: "Developer vaults as the source for local and preview env.",
    mono: "1P",
    color: "#3b82f6",
  },
  {
    name: "Doppler",
    category: "Secrets & env",
    blurb: "Pull configs into nodes, jobs and ephemeral environments.",
    mono: "Dp",
    color: "#a3a3ff",
  },
  {
    name: "AEL",
    category: "Specs",
    blurb: "Spec items linked to code, checked on every intent.",
    mono: "AE",
    color: "#22d3ee",
  },
]

export const CONFIG_FILES: { name: string; about: string; yaml: string }[] = [
  {
    name: "policy.yaml",
    about: "Risk zones, approvals and agent budgets",
    yaml: `# .gittem/policy.yaml
zones:
  payments:
    paths: [crates/payments/**, crates/api/src/routes/refunds.rs]
    risk: high
    approvals: { humans: 1, owners: [maria] }
    reviewers: [security-reviewer, migration-reviewer]
  orders:
    paths: [crates/orders/**]
    risk: medium
    approvals: { humans: 0, audit_sample: 0.2 }
  tests:
    paths: ["**/tests/**"]
    risk: low          # agents may auto-merge with full evidence
  docs:
    paths: [docs/**]
    risk: low

agents:
  default_budget: { tokens_per_day: 20M, usd_per_day: 40 }
  reviewer_must_differ_from_author: true
`,
  },
  {
    name: "structure.yaml",
    about: "Repo schema enforced on every write",
    yaml: `# .gittem/structure.yaml
rules:
  max_file_lines: 600
  max_function_lines: 80
  tests:
    rust: "crates/*/tests/**"      # integration tests live next to the crate
  layout:
    - path: crates/*/src/lib.rs
      required: true
  forbid:
    - pattern: "**/*.orig"
    - pattern: "**/node_modules/**"
  dependencies:
    - from: crates/api/**
      may_not_import: crates/billing/src/worker.rs
duplication:
  max_percent: 3.0
  warn_agents_live: true
`,
  },
  {
    name: "compute.yaml",
    about: "Placement policy and compute providers",
    yaml: `# .gittem/compute.yaml
placement:
  prefer:
    - node: mac-mini          # always-on, has my Claude subscription
    - kind: cloud
    - kind: laptop
      when: interactive
  secrets: owned-hardware-only
  wake_on_lan: [mac-mini]

providers:
  ci: blacksmith              # or: boat, depot, self
  sandboxes: e2b              # or: modal, daytona, fabric
  fallback: fabric

cache:
  peers: true                 # nodes share build caches
  remote: gittem              # content-addressed, shared with CI
`,
  },
  {
    name: "env.yaml",
    about: "One environment for laptops, nodes, CI and agents",
    yaml: `# .gittem/env.yaml  — replaces CI YAML, devcontainers and compose
toolchains:
  rust: 1.92
  node: 24
  pnpm: 11
system: [protobuf, libpq]

services:
  postgres: { image: postgres:17, port: 5432 }
  redis:    { image: redis:8 }
  stripe-mock: { image: stripe/stripe-mock:latest }

jobs:
  test:  cargo nextest run --workspace
  lint:  cargo clippy --all-targets -- -D warnings
  e2e:   pnpm --dir admin playwright test
`,
  },
]

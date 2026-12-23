// Secrets: names, stages and policy, never values (/api/secrets). Shapes from docs/reference/api.md.

export type SecretName = {
  name: string
  /** stage | shared | personal | cross | value | local */
  kind: string
  /** The source's secret name, or "local" / "policy". */
  from: string
  /** False when the policy withholds it from agents. */
  agents: boolean
  /** Hosts gm puts the value into requests to; agents' commands get a placeholder. */
  proxy: string[]
  /** gm logs in to this database for agents' commands, which don't get the password. */
  database: boolean
  /** Agents need a person's yes: once per session, or for every run. */
  approval: "session" | "run" | null
}

/** An agent's request to use secrets, or to call an extension's tool (/api/secrets/approvals). */
export type SecretRequest = {
  id: string
  project: string
  at: number
  who: string
  stage: string
  names: string[]
  every: "session" | "run"
  command: string
  folder: string
  /** `names` has an extension's tool, and `command` the call to it. Older hubs leave it out. */
  tool?: boolean
  /** False: approved, and in force until the agent's session ends. */
  waiting: boolean
}

export type SecretProxyRule = { name: string; hosts: string[]; url: boolean }

/** The variable with the database's URL, or the variables with its parts. */
export type SecretDatabaseRule =
  | { url: string }
  | { password: string; host: string; port: string; user: string }

export type SecretStage = {
  stage: string
  synced_at: number | null
  names: SecretName[]
  failed: string[]
  /** Agents may use this stage. */
  agents: boolean
}

export type SecretEvent = {
  at: number
  who: string
  action: string
  stage: string
  detail: string
  names: number
  allowed: boolean
}

/** Reviewed: { Reviewed: "origin/main" } | "Trusted" | "Working" */
export type SecretPolicyFrom = { Reviewed: string } | "Trusted" | "Working"

export type SecretsView =
  | {
      configured: false
      keystore: string
      /** Stages another checkout of this repo synced; agents can't use them here. */
      stored?: SecretStage[]
    }
  | {
      configured: true
      policy: SecretPolicyFrom
      agent_policy: SecretPolicyFrom | null
      agent_policy_error: string | null
      source: { kind: string; region?: string; profile?: string }
      default_stage: string
      stages: SecretStage[]
      agents: {
        stages: string[]
        deny: string[]
        commands: string[]
        proxy: SecretProxyRule[]
        databases: SecretDatabaseRule[]
        approve: { name: string; every: "session" | "run" }[]
      }
      apps: string[]
      keystore: string
      audit: SecretEvent[]
    }

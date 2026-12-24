// Secrets: names, stages and policy, never values (/api/secrets). Shapes from docs/reference/api.md.

export type SecretName = {
  name: string
  /** stage | shared | personal | cross | value | local */
  kind: string
  /** The source's secret name, or "local" / "policy". */
  from: string
  /** Whether agents get it, under the policy they work under. */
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
      /** Why the checkout's policy can't be read, when it has one. */
      policy_error?: string | null
      /** The policy agents work under here, and why they have none. */
      agent_policy?: SecretPolicyFrom | null
      agent_policy_error?: string | null
      /** Stages another checkout of this repo synced. */
      stored?: SecretStage[]
    }
  | {
      configured: true
      /** The checkout's own policy, and the one agents work under. */
      policy: SecretPolicyFrom
      agent_policy: SecretPolicyFrom | null
      agent_policy_error: string | null
      /** What a person should know about the checkout's own. */
      policy_warnings: string[]
      /** Apps whose folder isn't in the checkout, each as a sentence. */
      missing_apps: string[]
      /** The sections in which the checkout's own differs from the one agents use. */
      differs: string[]
      source: { kind: string; region?: string; profile?: string }
      default_stage: string
      stages: SecretStage[]
      /** The rules agents work under; null when they get no secrets. */
      agents: {
        stages: string[]
        deny: string[]
        commands: string[]
        proxy: SecretProxyRule[]
        databases: SecretDatabaseRule[]
        approve: { name: string; every: "session" | "run" }[]
      } | null
      apps: string[]
      keystore: string
      audit: SecretEvent[]
    }

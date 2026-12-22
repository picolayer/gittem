/** `GET /api/github`: what the hub uses of GitHub's request limits, per account. */

export interface GithubLimit {
  limit: number
  used: number
  remaining: number
  resets_at: number
}

export interface GithubAccount {
  id: string
  label: string
  /** The person's own sign-in, shared with their `gh`, or a GitHub App's installation. */
  kind: "person" | "app"
  /** By GitHub's name for the limit: `core` is REST. */
  limits: Record<string, GithubLimit>
  /** GitHub refused: nothing is sent until then. */
  waiting_until: number | null
  /** Which limit it waits for, or `*` for all of GitHub. */
  waiting_for: string | null
  requests: number
  unchanged: number
  from_cache: number
  refused: number
  by: [string, number][]
}

/** A GitHub App made for this hub. */
export interface GithubApp {
  id: number
  slug: string
  name: string
  host: string
  owner: string
  personal: boolean
  url: string
  added_at: number
  /** null: GitHub couldn't be asked. */
  installed: boolean | null
  install_url: string
  settings_url: string
}

export interface GithubUsage {
  accounts: GithubAccount[]
  apps: GithubApp[]
  text: string
}

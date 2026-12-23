// The project's contracts and what changes do to them (/api/contracts).

export type ContractFormat =
  "open_api" | "async_api" | "json_schema" | "graphql" | "protobuf" | "route"

export interface ContractFile {
  path: string
  format: ContractFormat
  /** Operations, types, messages or fields in it. */
  size: number
}

export interface ContractUser {
  path: string
  line: number
  /** It uses what broke; otherwise it only names it. */
  sure: boolean
  /** The other worktree whose unmerged work it is. */
  worktree?: string
}

export interface ContractChange {
  path: string
  line: number | null
  format: ContractFormat
  name: string
  what: string
  level: "breaking" | "unclear"
  breaks: "readers" | "writers" | "both"
  fix: string
  /** The operations it reaches. */
  reach?: string[]
  /** Other files that say the same. */
  also?: string[]
  users: ContractUser[]
  /** The commit or the file that says it's meant. */
  accepted?: string
}

/** One checkout's change to the contracts. */
export interface ContractWork {
  path: string
  label: string
  main: boolean
  base: string | null
  changes: ContractChange[]
  notes: string[]
}

export interface ContractsReport {
  project: string
  contracts: ContractFile[]
  work: ContractWork[]
}

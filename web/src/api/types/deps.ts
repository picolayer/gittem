// Dependencies, licenses and vulnerabilities (/api/deps). Shapes from docs/reference/api.md.

export type LicenseClass =
  | "public_domain"
  | "permissive"
  | "weak_copyleft"
  | "strong_copyleft"
  | "network_copyleft"
  | "restricted"
  | "unknown"

export type Ecosystem = "pypi" | "npm" | "cargo" | "golang" | "nuget"

export interface DepVuln {
  id: string
  aliases: string[]
  summary: string | null
  /** critical | high | moderate | low, or e.g. "unmaintained" for informational advisories. */
  severity: string | null
  /** First fixed version for the installed one. */
  fixed: string | null
  published: string | null
  url: string
}

export interface DepComponent {
  purl: string
  ecosystem: Ecosystem
  name: string
  version: string
  direct: boolean
  dev: boolean
  public: boolean
  lockfiles: string[]
  /** What a vulnerability in it exposes: it ships, it's for development, or only prototypes, examples and demos use it. */
  used_as: "runtime" | "dev" | "prototype"
  /** Lockfiles where it is dev-only while others use it at runtime. */
  dev_in?: string[]
  /** Workspace lockfiles that pin it only for their prototype packages. */
  prototype_in?: string[]
  required_by: string[]
  hash?: [string, string]
  license?: string
  license_class: LicenseClass
  license_source?: string
  published_at?: string
  latest?: string
  latest_published_at?: string
  deprecated?: string
  repo?: string
  vulns?: DepVuln[]
  /** false: no advisory lookup has answered for it (yet), so no `vulns` says nothing. */
  advisories_checked?: false
}

export interface LicenseFinding {
  severity: "error" | "warning" | "info"
  purl: string
  name: string
  version: string
  license: string | null
  class: LicenseClass
  rule: string
  message: string
}

export interface DepsInventory {
  project: { spdx: string | null; class: LicenseClass; source: string | null }
  distribution: string
  lockfiles: { path: string; ecosystem: Ecosystem; packages: number }[]
  unsupported: string[]
  components: DepComponent[]
  findings: LicenseFinding[]
  summary: {
    total: number
    direct: number
    dev: number
    by_ecosystem: Record<string, number>
    by_license_class: Record<string, number>
    license_known: number
    license_errors: number
    license_warnings: number
    vulnerable: number
    vulns: number
    vulns_by_severity: Record<string, number>
    outdated: number
    deprecated: number
    /** Public packages: the ones that can be looked up. */
    public?: number
    /** Of those, how many no lookup has answered for; older hubs don't send these. */
    advisories_unchecked?: number
    registry_unchecked?: number
  }
  /** none | running | done | partial | offline */
  enrichment: {
    status: string
    at: number | null
    looked_up: number
    duration_ms: number
    errors: string[]
  }
  duration_ms: number
}

export interface DepsPackage {
  component: DepComponent
  class_label: string
  findings: LicenseFinding[]
  other_versions: string[]
  releases: {
    total: number
    versions: {
      version: string
      published_at: string | null
      latest: boolean
      deprecated: boolean
    }[]
  } | null
  project_license: string | null
}

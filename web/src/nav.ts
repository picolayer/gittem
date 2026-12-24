import {
  UsersIcon,
  GitBranchIcon,
  BellRingIcon,
  MessageSquareTextIcon,
  ActivityIcon,
  BlocksIcon,
  BotIcon,
  BookCheckIcon,
  AppWindowIcon,
  BrainIcon,
  Code2Icon,
  CpuIcon,
  ContainerIcon,
  FileJson2Icon,
  GitMergeIcon,
  GitPullRequestIcon,
  ScrollTextIcon,
  GaugeIcon,
  InboxIcon,
  KeyRoundIcon,
  LayoutDashboardIcon,
  PlugIcon,
  RocketIcon,
  MapIcon,
  SettingsIcon,
  ShieldAlertIcon,
  ShieldCheckIcon,
  TargetIcon,
  TerminalSquareIcon,
  TimerIcon,
  TrendingUpIcon,
  ImportIcon,
  MonitorPlayIcon,
  PackageIcon,
  RadioTowerIcon,
  BoxesIcon,
  PaletteIcon,
  WorkflowIcon,
  SkullIcon,
  FlagIcon,
  FlaskConicalIcon,
  FootprintsIcon,
  NotebookPenIcon,
  type LucideIcon,
} from "lucide-react"

export const SITE_URL = "https://gittem.com"
export const SOURCE_URL = "https://github.com/picolayer/gittem"
/**
 * A page of the docs (`docs/<path>`) on gittem.com/docs, e.g. `guide/in-flight.md#watches`.
 * `scripts/site/build.py --check` fails when the page or its heading doesn't exist.
 */
export const docsUrl = (path: string) => {
  const [file, anchor] = path.split("#")
  const page = file === "README.md" ? "" : file.replace(/\.md$/, "/")
  return `${SITE_URL}/docs/${page}${anchor ? `#${anchor}` : ""}`
}
export const VISION_URL =
  "https://github.com/picolayer/gittem/blob/main/docs/VISION.md"

export interface NavItem {
  title: string
  to: string
  icon: LucideIcon
  /** One line: what the page answers. Shown in the palette and on the roadmap. */
  description?: string
  /** Sample data, for a planned area: hidden unless Settings → Show previews is on. */
  preview?: boolean
  /** It is about machines, people or you, so it's there on a hub without a project. */
  withoutProject?: boolean
  keywords?: string[]
}

export interface NavGroup {
  label: string
  /** The question the group's pages answer. */
  hint: string
  items: NavItem[]
}

/** The home page sits above the groups. */
export const HOME: NavItem = {
  title: "Home",
  to: "/",
  description: "What needs attention across everything below",
  icon: LayoutDashboardIcon,
  keywords: ["overview", "attention", "dashboard", "home"],
}

export const INBOX: NavItem = {
  title: "Inbox",
  to: "/inbox",
  withoutProject: true,
  description: "What needs you, over all projects, most urgent first",
  icon: InboxIcon,
  keywords: ["notifications", "approvals", "attention", "todo", "snooze"],
}

/**
 * The sidebar. Each group answers one question a person asks, and a preview sits in the group its
 * finished page will belong to. See docs/ux/user-stories.md for why.
 */
export const NAV: NavGroup[] = [
  {
    label: "Work",
    hint: "What's happening right now?",
    items: [
      {
        title: "Worktrees",
        to: "/worktrees",
        description: "Every checkout and the agent working in it",
        icon: GitBranchIcon,
        keywords: [
          "branches",
          "checkouts",
          "agents",
          "parallel",
          "dirty",
          "changes",
        ],
      },
      {
        title: "Team",
        to: "/team",
        withoutProject: true,
        description:
          "Teammates' work and agents, the shared board, messages and cache",
        icon: UsersIcon,
        keywords: [
          "people",
          "coworkers",
          "teammates",
          "messages",
          "inbox",
          "board",
          "tasks",
          "claim",
          "leases",
          "cache",
          "invite",
        ],
      },
      {
        title: "Pull requests",
        to: "/pulls",
        description: "Pull requests, issues and projects, mirrored from GitHub",
        icon: GitPullRequestIcon,
        keywords: [
          "github",
          "pull requests",
          "prs",
          "issues",
          "projects",
          "board",
          "origin",
          "mirror",
        ],
      },
      {
        title: "Conflicts",
        to: "/conflicts",
        description: "Work that will collide before it merges",
        icon: GitMergeIcon,
        keywords: ["merge", "overlap", "rebase", "hotspots", "collisions"],
      },
      {
        title: "Watches",
        to: "/watches",
        description: "Wake an agent when a PR merges or CI fails",
        icon: BellRingIcon,
        keywords: ["wake", "notify", "merged", "ci", "events", "wait"],
      },
      {
        title: "Intents",
        to: "/intents",
        icon: TargetIcon,
        preview: true,
        keywords: ["pull request", "pr", "work"],
      },
    ],
  },
  {
    label: "Agents",
    hint: "What are my agents doing?",
    items: [
      {
        title: "Agent context",
        to: "/context",
        description: "Rules, MCP servers and how good your agents' context is",
        icon: BookCheckIcon,
        keywords: [
          "agent rules",
          "quality",
          "score",
          "context size",
          "tokens",
          "checks",
          "stale",
          "claude.md",
          "agents.md",
          "cursor rules",
          "copilot instructions",
          "gemini.md",
          "mcp",
          "mcp servers",
          "instructions",
          "consistency",
          "feedback",
          "report a bug",
          "irrelevant",
        ],
      },
      {
        title: "Left behind",
        to: "/effects",
        withoutProject: true,
        description:
          "What agents started outside the repository, and how to undo it",
        icon: FootprintsIcon,
        keywords: [
          "effects",
          "side effects",
          "cleanup",
          "containers",
          "docker",
          "background",
          "leftovers",
          "undo",
          "ledger",
        ],
      },
      {
        title: "Agents",
        to: "/agents",
        icon: BotIcon,
        preview: true,
        keywords: ["bots", "sessions", "models", "autonomy"],
      },
      {
        title: "Memory",
        to: "/memory",
        icon: BrainIcon,
        preview: true,
        keywords: ["decisions", "knowledge"],
      },
      {
        title: "Agent evals",
        to: "/agent-evals",
        icon: FlaskConicalIcon,
        preview: true,
        keywords: ["evals", "eval suites", "scores", "regressions", "models"],
      },
    ],
  },
  {
    label: "Code",
    hint: "What is this code?",
    items: [
      {
        title: "Code",
        to: "/code",
        description: "Symbols, files and the dependency graph",
        icon: Code2Icon,
        keywords: ["symbols", "graph", "files", "index", "search", "history"],
      },
      {
        title: "Services",
        to: "/services",
        description: "Apps, services, lambdas and how they connect",
        icon: WorkflowIcon,
        keywords: [
          "system map",
          "architecture",
          "topology",
          "apps",
          "lambdas",
          "apis",
          "microservices",
          "infrastructure",
          "compose",
          "docker",
          "connections",
        ],
      },
      {
        title: "Dependencies",
        to: "/dependencies",
        description: "Packages, licenses, vulnerabilities, SBOM",
        icon: BoxesIcon,
        keywords: [
          "packages",
          "licenses",
          "license",
          "sbom",
          "cyclonedx",
          "spdx",
          "vulnerabilities",
          "cve",
          "osv",
          "outdated",
          "lockfile",
          "npm",
          "pypi",
          "cargo",
          "nuget",
        ],
      },
      {
        title: "Design system",
        to: "/design",
        description: "Tokens, components and variants",
        icon: PaletteIcon,
        keywords: [
          "components",
          "tokens",
          "colors",
          "theme",
          "preview",
          "storybook",
          "shadcn",
          "ui",
          "variants",
          "design.md",
          "style guide",
        ],
      },
      {
        title: "Changelog",
        to: "/changelog",
        description:
          "What the next release says, and whether a change has its entry",
        icon: NotebookPenIcon,
        keywords: [
          "changelog",
          "release notes",
          "changes",
          "version",
          "semver",
        ],
      },
      {
        title: "Contracts & APIs",
        to: "/contracts",
        description: "API, schema and event files, and what changes break",
        icon: FileJson2Icon,
        keywords: [
          "schema",
          "openapi",
          "swagger",
          "asyncapi",
          "json schema",
          "graphql",
          "protobuf",
          "grpc",
          "breaking changes",
        ],
      },
    ],
  },
  {
    label: "Health",
    hint: "Is the code getting better or worse?",
    items: [
      {
        title: "Coverage",
        to: "/coverage",
        description:
          "What tests run, over time, and what your change leaves untested",
        icon: ShieldCheckIcon,
        keywords: [
          "test coverage",
          "untested",
          "patch coverage",
          "pytest-cov",
          "llvm-cov",
          "lcov",
          "trend",
        ],
      },
      {
        title: "Dead code",
        to: "/dead-code",
        description: "Symbols and files nothing uses",
        icon: SkullIcon,
        keywords: [
          "unused",
          "unreachable",
          "orphan",
          "delete",
          "cleanup",
          "knip",
        ],
      },
      {
        title: "Comments",
        to: "/comments",
        description: "TODOs, commented-out code, suppressions, docs coverage",
        icon: MessageSquareTextIcon,
        keywords: [
          "todo",
          "fixme",
          "hack",
          "commented out",
          "placeholders",
          "suppressions",
          "eslint-disable",
          "noqa",
          "docs",
          "documentation",
        ],
      },
      {
        title: "Review & Health",
        to: "/health",
        icon: GaugeIcon,
        preview: true,
        keywords: ["complexity", "duplication", "ratchet"],
      },
      {
        title: "Security",
        to: "/security",
        icon: ShieldAlertIcon,
        preview: true,
        keywords: ["semgrep", "osv", "findings"],
      },
      {
        title: "Benchmarks",
        to: "/benchmarks",
        icon: TrendingUpIcon,
        preview: true,
        keywords: [
          "perf",
          "performance",
          "criterion",
          "regression",
          "k6",
          "hyperfine",
        ],
      },
      {
        title: "UI tests & perf",
        to: "/ui-tests",
        icon: MonitorPlayIcon,
        preview: true,
        keywords: [
          "playwright",
          "e2e",
          "browser",
          "performance",
          "interaction budget",
          "flaky",
          "web vitals",
          "trace",
        ],
      },
    ],
  },
  {
    label: "Ship",
    hint: "What's running and live?",
    items: [
      {
        title: "Jobs",
        to: "/jobs",
        withoutProject: true,
        description: "Commands on your machines and GitHub Actions runs",
        icon: TerminalSquareIcon,
        keywords: ["run", "command", "ci", "cd", "actions", "workflow runs"],
      },
      {
        title: "CI wait",
        to: "/ci-wait",
        description: "How long PRs wait on CI, and why",
        icon: TimerIcon,
        keywords: [
          "ci",
          "wait",
          "report",
          "flaky",
          "re-run",
          "critical path",
          "merge time",
          "actions",
        ],
      },
      {
        title: "Environments",
        to: "/environments",
        icon: RocketIcon,
        preview: true,
        keywords: ["deploys", "previews", "neon"],
      },
      {
        title: "Promotion & Flags",
        to: "/promotion",
        icon: FlagIcon,
        preview: true,
        keywords: [
          "develop",
          "staging",
          "production",
          "promote",
          "hotfix",
          "reset",
          "feature flags",
          "launchdarkly",
          "openfeature",
          "rollout",
        ],
      },
      {
        title: "Releases & Deploy",
        to: "/releases",
        icon: PackageIcon,
        preview: true,
        keywords: [
          "release",
          "deploy",
          "ota",
          "firmware",
          "robots",
          "fleet",
          "rollout",
          "kubernetes",
          "ecs",
          "mender",
          "balena",
          "app store",
          "sbom",
        ],
      },
      {
        title: "Observability",
        to: "/observability",
        icon: ActivityIcon,
        preview: true,
        keywords: ["sentry", "errors", "logs"],
      },
      {
        title: "Devices & Logs",
        to: "/telemetry",
        icon: RadioTowerIcon,
        preview: true,
        keywords: [
          "telemetry",
          "logs",
          "metrics",
          "devices",
          "robots",
          "edge",
          "datadog",
          "loki",
          "cloudwatch",
          "agent access",
        ],
      },
      {
        title: "Apps & Artifacts",
        to: "/apps",
        icon: AppWindowIcon,
        preview: true,
        keywords: [
          "dashboards",
          "internal tools",
          "reports",
          "hosting",
          "share",
        ],
      },
      {
        title: "Import CI/CD",
        to: "/ci-import",
        icon: ImportIcon,
        preview: true,
        keywords: [
          "jenkins",
          "github actions",
          "gitlab ci",
          "migrate",
          "pipelines",
          "parity",
          "workflows",
          "jenkinsfile",
        ],
      },
    ],
  },
  {
    label: "Machines",
    hint: "What runs the work?",
    items: [
      {
        title: "Nodes",
        to: "/nodes",
        withoutProject: true,
        description: "Your machines, as one fabric",
        icon: CpuIcon,
        keywords: ["devices", "machines", "fabric"],
      },
      {
        title: "Resources",
        to: "/resources",
        withoutProject: true,
        description:
          "Docker and other software this machine runs for agents, started when needed",
        icon: ContainerIcon,
        keywords: [
          "docker",
          "orbstack",
          "colima",
          "podman",
          "containers",
          "engine",
          "on demand",
          "idle",
          "battery",
          "memory",
        ],
      },
    ],
  },
  {
    label: "Settings",
    hint: "How is it set up?",
    items: [
      {
        title: "Settings",
        to: "/settings",
        withoutProject: true,
        description: "Hub, appearance, previews, sign out",
        icon: SettingsIcon,
        keywords: [
          "sign out",
          "theme",
          "dark mode",
          "previews",
          "token",
          "policy",
          "config",
          "yaml",
        ],
      },
      {
        title: "Secrets",
        to: "/secrets",
        description:
          "Secrets on this machine, what agents may use, and who used them",
        icon: KeyRoundIcon,
        keywords: [
          "secrets & env",
          "gm run",
          "agent permissions",
          "audit",
          "env",
          "variables",
          "vault",
          "aws secrets manager",
          "1password",
          "doppler",
          "rotation",
        ],
      },
      {
        title: "Extensions",
        to: "/extensions",
        description:
          "Your team's own tools, for agents and people: what each may do, and who called it",
        icon: BlocksIcon,
        keywords: [
          "plugins",
          "internal tools",
          "mcp",
          "trust",
          "permissions",
          "gm ext",
        ],
      },
      {
        title: "Integrations",
        to: "/integrations",
        icon: PlugIcon,
        preview: true,
        keywords: ["github", "slack", "linear"],
      },
      {
        title: "Event log & Backups",
        to: "/events",
        icon: ScrollTextIcon,
        preview: true,
        keywords: [
          "audit",
          "events",
          "backup",
          "restore",
          "disaster recovery",
          "point in time",
        ],
      },
    ],
  },
]

/** Lists every preview, and is always the last item in the sidebar. */
export const ROADMAP_PAGE: NavItem = {
  title: "Roadmap",
  to: "/roadmap",
  description: "Planned areas, each with a preview page of sample data",
  icon: MapIcon,
  keywords: ["planned", "previews", "coming"],
}

const EVERY_PAGE = [HOME, INBOX, ...NAV.flatMap((g) => g.items)]
/** Pages that work on your data. */
export const ALL_NAV = EVERY_PAGE.filter((n) => !n.preview)
/** Pages of sample data, for planned areas. */
export const ALL_ROADMAP = EVERY_PAGE.filter((n) => n.preview)
/** The previews, by the group each will belong to. */
export const ROADMAP: NavGroup[] = NAV.map((g) => ({
  ...g,
  items: g.items.filter((n) => n.preview),
})).filter((g) => g.items.length > 0)

/** The entry above that a path belongs to: the one with the longest path. */
function entry(pathname: string): NavItem | undefined {
  return [...EVERY_PAGE, ROADMAP_PAGE]
    .filter((n) => pathname === n.to || pathname.startsWith(`${n.to}/`))
    .sort((a, b) => b.to.length - a.to.length)[0]
}

/** What a page is called, for the browser's title. */
export function pageTitle(pathname: string): string | null {
  return entry(pathname)?.title ?? null
}

/** Whether a page shows a project's data, and is empty without one. */
export function needsProject(pathname: string): boolean {
  const at = entry(pathname)
  return !!at && at !== ROADMAP_PAGE && !at.preview && !at.withoutProject
}

/** Old URLs that moved, so links and bookmarks keep working. */
export const REDIRECTS: Record<string, string> = {
  "/forge": "/pulls",
  "/rules": "/context",
}

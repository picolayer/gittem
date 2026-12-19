import { useEffect, useMemo, useRef, useState } from "react"
import { Link, useSearchParams } from "react-router"
import {
  BookOpenIcon,
  CircleCheckIcon,
  LightbulbIcon,
  ComponentIcon,
  ExternalLinkIcon,
  FileTextIcon,
  Loader2Icon,
  PaletteIcon,
  PlayIcon,
  SearchIcon,
  SquareIcon,
  SwatchBookIcon,
  TriangleAlertIcon,
} from "lucide-react"
import { toast } from "sonner"

import { api } from "@/api/client"
import { useHub } from "@/api/store"
import type {
  DesignApp,
  DesignComponent,
  DesignIssue,
  DesignIssueKind,
  DesignToken,
} from "@/api/types"
import { useApi } from "@/api/use-api"
import { CopyBlock } from "@/components/app/copy"
import {
  EmptyState,
  Mono,
  Page,
  PageHeader,
  SectionTitle,
  Stat,
} from "@/components/app/page"
import { useTheme } from "@/components/theme-provider"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { num } from "@/lib/format"
import { cn } from "@/lib/utils"
import { oneOf } from "@/lib/params"
import { showError } from "@/lib/errors"

const VIEWS = ["components", "issues", "tokens", "guide"] as const

function useDark() {
  const { theme } = useTheme()
  const [systemDark, setSystemDark] = useState(
    () => matchMedia("(prefers-color-scheme: dark)").matches
  )
  useEffect(() => {
    const mq = matchMedia("(prefers-color-scheme: dark)")
    const on = () => setSystemDark(mq.matches)
    mq.addEventListener("change", on)
    return () => mq.removeEventListener("change", on)
  }, [])
  return theme === "dark" || (theme === "system" && systemDark)
}

export function DesignPage() {
  const project = useHub((s) => s.selectedProject)
  const [params, setParams] = useSearchParams()
  // Re-read when the hub reindexes (files changed): served from its cache, so it's cheap.
  const codeVersion = useHub((s) => s.codeVersion)
  const { data, error, loading, reload } = useApi(
    () => api.design(),
    [project, codeVersion]
  )
  const apps = data?.apps ?? []
  const appRoot = params.get("app") ?? apps[0]?.root ?? ""
  const app = apps.find((a) => a.root === appRoot) ?? apps[0]
  const view = oneOf(params.get("view"), VIEWS, "components")
  const set = (k: string, v: string | null) =>
    setParams(
      (p) => {
        if (v === null) p.delete(k)
        else p.set(k, v)
        return p
      },
      { replace: true }
    )

  return (
    <Page>
      <PageHeader
        icon={PaletteIcon}
        title="Design system"
        description="What the UI is built from: tokens, components and their variants. Agents read it (MCP design_system, DESIGN.md) to reuse what exists instead of inventing new styles; live previews render the real components with the app's own build."
        actions={<WriteGuide />}
      />
      {error && !data && (
        <EmptyState
          icon={TriangleAlertIcon}
          title="Couldn't read the design system"
        >
          {error}
        </EmptyState>
      )}
      {loading && !data && (
        <div className="flex items-center gap-2 text-sm text-muted-foreground">
          <Loader2Icon className="size-4 animate-spin" /> Reading components and
          tokens…
        </div>
      )}
      {data && apps.length === 0 && (
        <EmptyState icon={ComponentIcon} title="No UI apps found">
          gittem looks for React, Vue, Svelte and Solid apps (a package.json
          with the framework and a src, app or components folder).
        </EmptyState>
      )}
      {app && (
        <>
          {apps.length > 1 && (
            <Tabs value={app.root} onValueChange={(v) => set("app", String(v))}>
              <TabsList>
                {apps.map((a) => (
                  <TabsTrigger key={a.root} value={a.root}>
                    {a.root || "(root)"}{" "}
                    <span className="ml-1 text-muted-foreground tabular-nums">
                      {a.components.length}
                    </span>
                  </TabsTrigger>
                ))}
              </TabsList>
            </Tabs>
          )}
          <AppFacts app={app} />
          <div className="grid grid-cols-2 gap-3 lg:grid-cols-4">
            <Stat
              label="Primitives"
              value={num(
                app.components.filter((c) => c.kind === "primitive").length
              )}
              hint={app.ui_dir ?? "no UI kit folder"}
              icon={SquareIcon}
            />
            <Stat
              label="Shared components"
              value={num(
                app.components.filter((c) => c.kind === "composite").length
              )}
              hint="reused across the app"
              icon={ComponentIcon}
            />
            <Stat
              label="Color tokens"
              value={num(app.tokens.filter((t) => t.kind === "color").length)}
              hint={app.css ?? app.theme_file ?? "none found"}
              icon={SwatchBookIcon}
            />
            <Stat
              label="Variants"
              value={num(
                app.components.reduce(
                  (n, c) =>
                    n + c.variants.reduce((m, g) => m + g.options.length, 0),
                  0
                )
              )}
              hint={`in ${app.components.filter((c) => c.variants.length > 0).length} components`}
              icon={PaletteIcon}
            />
          </div>
          <Tabs value={view} onValueChange={(v) => set("view", String(v))}>
            <TabsList>
              <TabsTrigger value="components">Components</TabsTrigger>
              <TabsTrigger value="issues">
                Issues
                {app.issues.length > 0 && (
                  <span className="ml-1 text-muted-foreground tabular-nums">
                    {app.issues.length}
                  </span>
                )}
              </TabsTrigger>
              <TabsTrigger value="tokens">Tokens</TabsTrigger>
              <TabsTrigger value="guide">Agent guide</TabsTrigger>
            </TabsList>
          </Tabs>
          {view === "components" && (
            <ComponentsView
              key={app.root}
              app={app}
              onChanged={reload}
              selected={params.get("c")}
              onSelect={(c) => set("c", c)}
            />
          )}
          {view === "issues" && <IssuesView key={app.root} app={app} />}
          {view === "tokens" && <TokensView app={app} />}
          {view === "guide" && <GuideView app={app} />}
        </>
      )}
    </Page>
  )
}

function AppFacts({ app }: { app: DesignApp }) {
  return (
    <div className="flex flex-wrap items-center gap-x-4 gap-y-1.5 text-xs text-muted-foreground">
      <span>
        <span className="text-foreground">{app.framework}</span> · {app.bundler}
      </span>
      {app.libraries.length > 0 && (
        <span className="flex flex-wrap items-center gap-1">
          {app.libraries.map((l) => (
            <Badge key={l} variant="outline" className="font-normal">
              {l}
            </Badge>
          ))}
        </span>
      )}
      {app.css && (
        <span>
          styles <Mono>{app.css}</Mono>
        </span>
      )}
      {app.theme_file && (
        <span>
          theme <Mono>{app.theme_file}</Mono>
        </span>
      )}
      {app.icon_library && <span>icons {app.icon_library}</span>}
      {app.fonts.length > 0 && <span>fonts {app.fonts.join(", ")}</span>}
      {app.guidance.map((g) => (
        <span key={g} className="flex items-center gap-1 text-foreground">
          <BookOpenIcon className="size-3.5" /> {g}
        </span>
      ))}
      {app.storybook && <span>Storybook</span>}
    </div>
  )
}

// ---- issues ----

const KIND_LABEL: Record<DesignIssueKind, string> = {
  duplicate: "Same name",
  merge: "Merge candidates",
  family: "Too many variants",
  bypass: "Wrapper skipped",
  hardcoded: "Literal colors",
  inline: "Inline styles",
  unused: "Unused",
}

const SEVERITY_DOT: Record<DesignIssue["severity"], string> = {
  high: "bg-red-500",
  medium: "bg-amber-500",
  low: "bg-muted-foreground/50",
}

function IssuesView({ app }: { app: DesignApp }) {
  const [kind, setKind] = useState<DesignIssueKind | "all">("all")
  const counts = useMemo(() => {
    const m = new Map<DesignIssueKind, number>()
    for (const i of app.issues) m.set(i.kind, (m.get(i.kind) ?? 0) + 1)
    return m
  }, [app])
  const list =
    kind === "all" ? app.issues : app.issues.filter((i) => i.kind === kind)
  if (app.issues.length === 0)
    return (
      <EmptyState icon={CircleCheckIcon} title="No issues found">
        No same-named or near-copy components, no skipped wrappers, no literal
        colors.
      </EmptyState>
    )
  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap gap-1.5">
        <KindChip
          active={kind === "all"}
          onClick={() => setKind("all")}
          label="All"
          n={app.issues.length}
        />
        {(Object.keys(KIND_LABEL) as DesignIssueKind[])
          .filter((k) => counts.has(k))
          .map((k) => (
            <KindChip
              key={k}
              active={kind === k}
              onClick={() => setKind(k)}
              label={KIND_LABEL[k]}
              n={counts.get(k)!}
            />
          ))}
      </div>
      <div className="flex flex-col gap-3">
        {list.map((i, n) => (
          <IssueCard
            key={`${i.kind}-${n}-${i.title}`}
            issue={i}
            root={app.root}
          />
        ))}
      </div>
    </div>
  )
}

function KindChip({
  active,
  onClick,
  label,
  n,
}: {
  active: boolean
  onClick: () => void
  label: string
  n: number
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      className={cn(
        "flex items-center gap-1.5 rounded-full border px-2.5 py-1 text-xs transition-colors",
        active
          ? "border-foreground bg-foreground text-background"
          : "text-muted-foreground hover:bg-muted hover:text-foreground"
      )}
    >
      {label} <span className="tabular-nums opacity-70">{n}</span>
    </button>
  )
}

function IssueCard({ issue, root }: { issue: DesignIssue; root: string }) {
  const [open, setOpen] = useState(false)
  const shown = open ? issue.items : issue.items.slice(0, 5)
  const more = issue.items.length - shown.length
  const fileHref = (path: string) =>
    `/code?tab=files&file=${encodeURIComponent(root ? `${root}/${path}` : path)}`
  return (
    <div className="rounded-xl border bg-card p-4">
      <div className="flex items-start gap-2.5">
        <span
          className={cn(
            "mt-1.5 size-2 shrink-0 rounded-full",
            SEVERITY_DOT[issue.severity]
          )}
          title={`${issue.severity} severity`}
        />
        <div className="flex min-w-0 flex-1 flex-col gap-1.5">
          <div className="flex flex-wrap items-baseline gap-x-2">
            <span className="text-sm font-medium">{issue.title}</span>
            <span className="text-xs text-muted-foreground">
              {KIND_LABEL[issue.kind]}
            </span>
          </div>
          <p className="text-xs text-muted-foreground">{issue.detail}</p>
          <p className="flex items-start gap-1.5 text-xs">
            <LightbulbIcon className="mt-px size-3.5 shrink-0 text-muted-foreground" />
            <span>{issue.suggestion}</span>
          </p>
          <div className="mt-1 flex flex-col">
            {shown.map((it) => (
              <Link
                key={it.path + (it.name ?? "")}
                to={fileHref(it.path)}
                className="flex min-w-0 items-baseline gap-2 rounded px-1.5 py-1 text-xs hover:bg-muted"
              >
                {it.name && (
                  <span className="shrink-0 font-medium">{it.name}</span>
                )}
                <Mono className="min-w-0 truncate text-muted-foreground">
                  {it.path}
                </Mono>
                <span className="ml-auto shrink-0 text-muted-foreground tabular-nums">
                  {[
                    it.note,
                    it.used_by !== null ? `used by ${num(it.used_by)}` : null,
                  ]
                    .filter(Boolean)
                    .join(" · ")}
                </span>
              </Link>
            ))}
            {(more > 0 || issue.count > issue.items.length) && (
              <div className="flex items-center gap-2 px-1.5 pt-1 text-xs text-muted-foreground">
                {more > 0 && (
                  <button
                    type="button"
                    className="text-foreground hover:underline"
                    onClick={() => setOpen(true)}
                  >
                    Show {more} more
                  </button>
                )}
                {issue.count > issue.items.length && (
                  <span>{num(issue.count)} in all</span>
                )}
              </div>
            )}
          </div>
        </div>
      </div>
    </div>
  )
}

// ---- components + live preview ----

function ComponentsView({
  app,
  selected,
  onSelect,
  onChanged,
}: {
  app: DesignApp
  selected: string | null
  onSelect: (c: string | null) => void
  onChanged: () => void
}) {
  const [query, setQuery] = useState("")
  const [url, setUrl] = useState<string | null>(app.preview_url)
  const [starting, setStarting] = useState(false)
  const list = useMemo(() => {
    const ql = query.trim().toLowerCase()
    return app.components.filter(
      (c) =>
        !ql ||
        c.name.toLowerCase().includes(ql) ||
        c.path.toLowerCase().includes(ql) ||
        c.parts.some((p) => p.toLowerCase().includes(ql))
    )
  }, [app, query])
  const current = app.components.find((c) => c.name === selected) ?? null

  const start = async () => {
    setStarting(true)
    try {
      const r = await api.startPreview(app.root)
      setUrl(r.url)
      onChanged()
    } catch (e) {
      showError("Couldn't start the preview", e)
    } finally {
      setStarting(false)
    }
  }
  const stop = async () => {
    try {
      await api.stopPreview(app.root)
    } catch (e) {
      showError("Couldn't stop the preview", e)
    }
    setUrl(null)
    onChanged()
  }

  const prims = list.filter((c) => c.kind === "primitive")
  const comps = list.filter((c) => c.kind === "composite")
  return (
    <div className="grid gap-5 lg:grid-cols-[300px_minmax(0,1fr)]">
      <div className="flex min-w-0 flex-col gap-3">
        <div className="relative">
          <SearchIcon className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-muted-foreground" />
          <Input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="Filter components"
            className="pl-8"
          />
        </div>
        <div className="flex max-h-[72vh] flex-col gap-4 overflow-y-auto pr-1">
          {prims.length > 0 && (
            <ComponentList
              title={`Primitives · ${app.ui_dir ?? ""}`}
              items={prims}
              selected={selected}
              onSelect={onSelect}
            />
          )}
          {comps.length > 0 && (
            <ComponentList
              title="Shared components (by use)"
              items={comps.slice(0, 200)}
              selected={selected}
              onSelect={onSelect}
            />
          )}
          {list.length === 0 && (
            <p className="text-xs text-muted-foreground">
              No components match.
            </p>
          )}
        </div>
      </div>
      <div className="flex min-w-0 flex-col gap-4">
        <SectionTitle
          right={
            url ? (
              <div className="flex items-center gap-1.5">
                {selected && (
                  <Button
                    size="sm"
                    variant="ghost"
                    onClick={() => onSelect(null)}
                  >
                    All primitives
                  </Button>
                )}
                <Button
                  size="sm"
                  variant="ghost"
                  render={<a href={url} target="_blank" rel="noreferrer" />}
                >
                  <ExternalLinkIcon /> Open
                </Button>
                <Button size="sm" variant="outline" onClick={stop}>
                  Stop
                </Button>
              </div>
            ) : null
          }
        >
          {current ? `Live preview · ${current.name}` : "Live preview"}
        </SectionTitle>
        {url ? (
          <PreviewFrame url={url} only={current?.name ?? null} />
        ) : app.preview_blocker ? (
          <EmptyState
            icon={TriangleAlertIcon}
            title="Live previews aren't available for this app"
          >
            {app.preview_blocker}
          </EmptyState>
        ) : (
          <div className="flex flex-col items-start gap-3 rounded-xl border border-dashed p-6">
            <p className="max-w-xl text-[13px] text-muted-foreground">
              Renders the app's real components with its own Vite config,
              aliases, Tailwind and global styles, every variant side by side,
              in light and dark. Menus, selects and dialogs are interactive.
            </p>
            <Button onClick={start} disabled={starting}>
              {starting ? (
                <Loader2Icon className="animate-spin" />
              ) : (
                <PlayIcon />
              )}{" "}
              Start live preview
            </Button>
          </div>
        )}
        {current && <ComponentDetails app={app} c={current} />}
      </div>
    </div>
  )
}

function ComponentList({
  title,
  items,
  selected,
  onSelect,
}: {
  title: string
  items: DesignComponent[]
  selected: string | null
  onSelect: (c: string) => void
}) {
  return (
    <div className="flex flex-col gap-1">
      <div className="px-2 text-[11px] font-medium text-muted-foreground">
        {title}
      </div>
      {items.map((c) => (
        <button
          key={c.path + c.name}
          type="button"
          onClick={() => onSelect(c.name)}
          className={cn(
            "flex flex-col items-start gap-0.5 rounded-md px-2 py-1.5 text-left hover:bg-muted",
            selected === c.name && "bg-muted"
          )}
        >
          <span className="flex w-full items-center justify-between gap-2 text-[13px]">
            <span className="truncate font-medium">{c.name}</span>
            {c.used_by > 0 && (
              <span className="shrink-0 text-[11px] text-muted-foreground tabular-nums">
                {num(c.used_by)} files
              </span>
            )}
          </span>
          <span className="w-full truncate font-mono text-[11px] text-muted-foreground">
            {c.path}
          </span>
          {c.variants.length > 0 && (
            <span className="text-[11px] text-muted-foreground">
              {c.variants
                .map((g) => `${g.name} ×${g.options.length}`)
                .join(" · ")}
            </span>
          )}
        </button>
      ))}
    </div>
  )
}

function PreviewFrame({ url, only }: { url: string; only: string | null }) {
  const dark = useDark()
  const ref = useRef<HTMLIFrameElement>(null)
  // The theme follows the GUI without reloading the frame.
  const [initialDark] = useState(dark)
  useEffect(() => {
    ref.current?.contentWindow?.postMessage(
      { type: "gittem:theme", theme: dark ? "dark" : "light" },
      "*"
    )
  }, [dark])
  const src = `${url}?theme=${initialDark ? "dark" : "light"}${only ? `&only=${encodeURIComponent(only)}` : ""}`
  return (
    <iframe
      ref={ref}
      title="Component preview"
      src={src}
      onLoad={() =>
        ref.current?.contentWindow?.postMessage(
          { type: "gittem:theme", theme: dark ? "dark" : "light" },
          "*"
        )
      }
      className="h-[64vh] w-full rounded-xl border bg-background"
    />
  )
}

function ComponentDetails({ app, c }: { app: DesignApp; c: DesignComponent }) {
  const path = app.root ? `${app.root}/${c.path}` : c.path
  return (
    <div className="grid gap-3 rounded-xl border p-4 text-[13px]">
      <div className="flex flex-wrap items-baseline gap-2">
        <span className="font-medium">{c.name}</span>
        <Mono className="text-muted-foreground">{path}</Mono>
        <Badge variant="outline" className="font-normal">
          {c.kind}
        </Badge>
        {c.used_by > 0 && (
          <span className="text-xs text-muted-foreground">
            imported by {num(c.used_by)} files
          </span>
        )}
      </div>
      {c.variants.map((g) => (
        <div key={g.name} className="flex flex-wrap items-center gap-1.5">
          <span className="w-16 font-mono text-[11px] text-muted-foreground">
            {g.name}
          </span>
          {g.options.map((o) => (
            <Badge
              key={o}
              variant={o === g.default ? "secondary" : "outline"}
              className="font-mono font-normal"
            >
              {o}
            </Badge>
          ))}
        </div>
      ))}
      {c.parts.length > 0 && (
        <div className="text-xs text-muted-foreground">
          Parts: <span className="font-mono">{c.parts.join(", ")}</span>
        </div>
      )}
      {c.stories && (
        <div className="text-xs text-muted-foreground">
          Stories in <Mono>{c.stories[0]}</Mono>: {c.stories[1].join(", ")}
        </div>
      )}
    </div>
  )
}

// ---- tokens ----

const isLiteral = (v: string | null) => !!v && !v.includes("var(")

function TokensView({ app }: { app: DesignApp }) {
  const colors = app.tokens.filter(
    (t) => t.kind === "color" && !t.name.startsWith("--color-")
  )
  const aliases = app.tokens.filter(
    (t) => t.kind === "color" && t.name.startsWith("--color-")
  )
  const radius = app.tokens.filter((t) => t.kind === "radius")
  const fonts = app.tokens.filter((t) => t.kind === "font")
  const other = app.tokens.filter(
    (t) => !["color", "radius", "font"].includes(t.kind)
  )
  if (app.tokens.length === 0)
    return (
      <EmptyState
        icon={SwatchBookIcon}
        title={
          app.tokens_note ? "Unsupported design system" : "No tokens in CSS"
        }
      >
        {app.tokens_note ? (
          <>{app.tokens_note}.</>
        ) : app.theme_file ? (
          <>
            This app keeps its theme in code: <Mono>{app.theme_file}</Mono>.
            Agents are pointed there.
          </>
        ) : (
          "No CSS custom properties or *.tokens.json files were found."
        )}
      </EmptyState>
    )
  return (
    <div className="flex flex-col gap-6">
      {colors.length > 0 && (
        <section className="flex flex-col gap-3">
          <SectionTitle>Colors · light / dark</SectionTitle>
          <div className="grid grid-cols-[repeat(auto-fill,minmax(210px,1fr))] gap-2">
            {colors.map((t) => (
              <ColorToken key={t.name} t={t} />
            ))}
          </div>
          {aliases.length > 0 && (
            <p className="text-xs text-muted-foreground">
              {aliases.length} more are utility mappings (<Mono>--color-*</Mono>
              ) of these.
            </p>
          )}
        </section>
      )}
      {radius.length > 0 && (
        <section className="flex flex-col gap-3">
          <SectionTitle>Radius</SectionTitle>
          <div className="flex flex-wrap gap-3">
            {radius.map((t) => (
              <div key={t.name} className="flex flex-col items-center gap-1.5">
                <div
                  className="size-14 border-2 border-foreground/70 bg-muted"
                  style={{ borderRadius: t.light ?? undefined }}
                />
                <Mono className="text-[11px]">{t.name}</Mono>
                <span className="max-w-32 truncate text-[11px] text-muted-foreground">
                  {t.light}
                </span>
              </div>
            ))}
          </div>
        </section>
      )}
      {fonts.length > 0 && (
        <section className="flex flex-col gap-2">
          <SectionTitle>Type</SectionTitle>
          {fonts.map((t) => (
            <div
              key={t.name}
              className="flex items-baseline gap-4 rounded-lg border px-4 py-3"
            >
              <Mono className="w-36 shrink-0 text-[11px] text-muted-foreground">
                {t.name}
              </Mono>
              <span
                className="truncate text-xl"
                style={{ fontFamily: t.light ?? undefined }}
              >
                Agentic Codebase 0123456789
              </span>
            </div>
          ))}
        </section>
      )}
      {other.length > 0 && (
        <section className="flex flex-col gap-2">
          <SectionTitle>Other</SectionTitle>
          <div className="grid gap-1 font-mono text-xs">
            {other.slice(0, 80).map((t) => (
              <div key={t.name} className="flex gap-3">
                <span className="w-56 shrink-0 truncate">{t.name}</span>
                <span className="truncate text-muted-foreground">
                  {t.light ?? t.dark}
                </span>
              </div>
            ))}
          </div>
        </section>
      )}
    </div>
  )
}

function ColorToken({ t }: { t: DesignToken }) {
  const dark = t.dark ?? t.light
  return (
    <div className="flex items-center gap-2.5 rounded-lg border p-2">
      <div className="flex h-9 w-14 shrink-0 overflow-hidden rounded-md border">
        <div
          className="flex-1"
          style={{ background: isLiteral(t.light) ? t.light! : undefined }}
        />
        <div
          className="flex-1"
          style={{ background: isLiteral(dark) ? dark! : undefined }}
        />
      </div>
      <div className="min-w-0">
        <div className="truncate font-mono text-xs">
          {t.name.replace(/^--/, "")}
        </div>
        <div
          className="truncate font-mono text-[10.5px] text-muted-foreground"
          title={`${t.light ?? "—"} / ${t.dark ?? "—"}`}
        >
          {t.light ?? "—"}
        </div>
      </div>
    </div>
  )
}

// ---- agent guide ----

function GuideView({ app }: { app: DesignApp }) {
  const { data, error } = useApi(() => api.designGuide(), [app.root])
  if (error)
    return (
      <EmptyState icon={TriangleAlertIcon} title="Couldn't build the guide">
        {error}
      </EmptyState>
    )
  if (!data)
    return <Loader2Icon className="size-4 animate-spin text-muted-foreground" />
  return (
    <div className="grid gap-5 xl:grid-cols-[minmax(0,1fr)_420px]">
      <div className="flex min-w-0 flex-col gap-2">
        <SectionTitle
          right={
            <span className="text-xs text-muted-foreground">
              {data.existing === "custom"
                ? "DESIGN.md is hand-written: gittem leaves it alone"
                : data.existing === "generated"
                  ? "DESIGN.md is up in the repo"
                  : "not written yet"}
            </span>
          }
        >
          DESIGN.md for agents
        </SectionTitle>
        <pre className="max-h-[64vh] overflow-auto rounded-xl border bg-muted/40 p-4 font-mono text-xs leading-relaxed whitespace-pre-wrap">
          {data.markdown}
        </pre>
      </div>
      <div className="flex flex-col gap-4">
        <div className="flex flex-col gap-2 rounded-xl border p-4 text-[13px]">
          <div className="flex items-center gap-2 font-medium">
            <FileTextIcon className="size-4" /> How agents get it
          </div>
          <p className="text-muted-foreground">
            The MCP tool <Mono>design_system</Mono> returns this guide (and,
            with <Mono>component</Mono>, one component's variants and parts).
            Writing <Mono>DESIGN.md</Mono> also covers agents without MCP.
          </p>
        </div>
        {data.checks && (
          <div className="flex flex-col gap-2">
            <SectionTitle>Enforce it: add to .gittem/checks.yaml</SectionTitle>
            <CopyBlock text={data.checks} />
          </div>
        )}
      </div>
    </div>
  )
}

function WriteGuide() {
  const [busy, setBusy] = useState(false)
  return (
    <Button
      variant="outline"
      disabled={busy}
      onClick={async () => {
        setBusy(true)
        try {
          const r = await api.writeDesignGuide()
          toast.success(`Wrote ${r.path}`, {
            description: "Agents read it before building UI.",
          })
        } catch (e) {
          showError("Couldn't write DESIGN.md", e)
        } finally {
          setBusy(false)
        }
      }}
    >
      {busy ? <Loader2Icon className="animate-spin" /> : <FileTextIcon />} Write
      DESIGN.md
    </Button>
  )
}

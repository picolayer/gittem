import { lazy, Suspense, useEffect, useState, type ComponentType } from "react"
import {
  BrowserRouter,
  Link,
  Navigate,
  Route,
  Routes,
  useLocation,
} from "react-router"
import { SearchIcon } from "lucide-react"

import { currentProjectId, useHub } from "@/api/store"
import { AppSidebar } from "@/components/app/app-sidebar"
import { CommandPalette } from "@/components/app/command-palette"
import { WordmarkSvg } from "@/components/app/logo"
import { Notifier } from "@/components/app/notifier"
import { OfflineBanner } from "@/components/app/offline-banner"
import { ProjectGate } from "@/components/app/project-gate"
import { TokenScreen } from "@/components/app/token-screen"
import { Panel, PanelGroup } from "@/components/app/panels"
import {
  SidebarInset,
  SidebarProvider,
  SidebarTrigger,
  useSidebar,
} from "@/components/ui/sidebar"
import { Button } from "@/components/ui/button"
import { SecretRequests } from "@/components/app/secret-requests"
import { Toaster } from "@/components/ui/sonner"
import { TooltipProvider } from "@/components/ui/tooltip"
import { OverviewPage } from "@/pages/overview"
import { INBOX, pageTitle, REDIRECTS } from "@/nav"

/**
 * Pages other than the Overview load as separate chunks, so the first screen downloads less.
 * Once the app is idle, every chunk is fetched in the background, so later navigation is instant.
 */
const importers: (() => Promise<unknown>)[] = []
function page<K extends string>(
  load: () => Promise<Record<K, ComponentType>>,
  name: K
) {
  importers.push(load)
  return lazy(() => load().then((m) => ({ default: m[name] })))
}
function prefetchPages() {
  const run = () => importers.forEach((load) => void load())
  if ("requestIdleCallback" in window)
    window.requestIdleCallback(run, { timeout: 2000 })
  else setTimeout(run, 500)
}
const NodesPage = page(() => import("@/pages/nodes"), "NodesPage")
const JobsPage = page(() => import("@/pages/jobs"), "JobsPage")
const CodePage = page(() => import("@/pages/code/index"), "CodePage")
const DependenciesPage = page(
  () => import("@/pages/dependencies"),
  "DependenciesPage"
)
const DesignPage = page(() => import("@/pages/design"), "DesignPage")
const ServicesPage = page(() => import("@/pages/services"), "ServicesPage")
const AgentRulesPage = page(
  () => import("@/pages/agent-rules"),
  "AgentRulesPage"
)
const IntentsPage = page(() => import("@/pages/intents"), "IntentsPage")
const InboxPage = page(() => import("@/pages/inbox"), "InboxPage")
const AgentsPage = page(() => import("@/pages/agents"), "AgentsPage")
const AgentEvalsPage = page(
  () => import("@/pages/agent-evals"),
  "AgentEvalsPage"
)
const MemoryPage = page(() => import("@/pages/memory"), "MemoryPage")
const HealthPage = page(() => import("@/pages/health"), "HealthPage")
const SecurityPage = page(() => import("@/pages/security"), "SecurityPage")
const EnvironmentsPage = page(
  () => import("@/pages/environments"),
  "EnvironmentsPage"
)
const ObservabilityPage = page(
  () => import("@/pages/observability"),
  "ObservabilityPage"
)
const IntegrationsPage = page(
  () => import("@/pages/integrations"),
  "IntegrationsPage"
)
const SettingsPage = page(() => import("@/pages/settings"), "SettingsPage")
const AppsPage = page(() => import("@/pages/apps"), "AppsPage")
const BenchmarksPage = page(
  () => import("@/pages/benchmarks"),
  "BenchmarksPage"
)
const SecretsPage = page(() => import("@/pages/secrets"), "SecretsPage")
const ContractsPage = page(() => import("@/pages/contracts"), "ContractsPage")
const PromotionPage = page(() => import("@/pages/promotion"), "PromotionPage")
const EventLogPage = page(() => import("@/pages/event-log"), "EventLogPage")
const ForgePage = page(() => import("@/pages/forge"), "ForgePage")
const WorktreesPage = page(() => import("@/pages/worktrees"), "WorktreesPage")
const CommentsPage = page(() => import("@/pages/comments"), "CommentsPage")
const ConflictsPage = page(() => import("@/pages/conflicts"), "ConflictsPage")
const WatchesPage = page(() => import("@/pages/watches"), "WatchesPage")
const EffectsPage = page(() => import("@/pages/effects"), "EffectsPage")
const ExtensionsPage = page(
  () => import("@/pages/extensions"),
  "ExtensionsPage"
)
const ResourcesPage = page(() => import("@/pages/resources"), "ResourcesPage")
const ChangelogPage = page(() => import("@/pages/changelog"), "ChangelogPage")
const TeamPage = page(() => import("@/pages/team"), "TeamPage")
const CiImportPage = page(() => import("@/pages/ci-import"), "CiImportPage")
const ReleasesPage = page(() => import("@/pages/releases"), "ReleasesPage")
const TelemetryPage = page(() => import("@/pages/telemetry"), "TelemetryPage")
const UiTestsPage = page(() => import("@/pages/ui-tests"), "UiTestsPage")
const DeadCodePage = page(() => import("@/pages/dead-code"), "DeadCodePage")
const CoveragePage = page(() => import("@/pages/coverage"), "CoveragePage")
const CiWaitPage = page(() => import("@/pages/ci-wait"), "CiWaitPage")
const RoadmapPage = page(() => import("@/pages/roadmap"), "RoadmapPage")
const NotFoundPage = page(() => import("@/pages/not-found"), "NotFoundPage")

/**
 * Shown only while a page's code loads on a cold deep link (later navigation is prefetched).
 * Invisible for the first 300 ms, so fast loads don't flash.
 */
function PageLoading() {
  return (
    <div className="flex flex-1 [animation:gm-appear_0s_300ms_forwards] items-center justify-center opacity-0">
      <div className="size-5 animate-spin rounded-full border-2 border-muted-foreground/30 border-t-muted-foreground" />
    </div>
  )
}

/** An old URL that moved: go to the new one, keeping the query (tabs, filters). */
function Moved({ to }: { to: string }) {
  const { search, hash } = useLocation()
  return <Navigate to={to + search + hash} replace />
}

/** `/code?tab=dead` became its own page. */
function CodeRoute() {
  const { search } = useLocation()
  if (new URLSearchParams(search).get("tab") === "dead")
    return <Navigate to="/dead-code" replace />
  return <CodePage />
}

/** On a phone the sidebar is a sheet: this bar opens it, and closes it once a page is picked. */
function MobileBar({ onOpenPalette }: { onOpenPalette: () => void }) {
  const { pathname } = useLocation()
  const { setOpenMobile } = useSidebar()
  useEffect(() => setOpenMobile(false), [pathname, setOpenMobile])
  return (
    <header className="flex h-11 shrink-0 items-center gap-2 pb-2 md:hidden">
      <SidebarTrigger aria-label="Open menu" className="size-9" />
      <Link to="/" aria-label="gittem home" className="flex items-center">
        <WordmarkSvg className="h-5" />
      </Link>
      <Button
        size="icon"
        variant="ghost"
        aria-label="Search"
        className="ml-auto size-9"
        onClick={onOpenPalette}
      >
        <SearchIcon />
      </Button>
    </header>
  )
}

/** `Conflicts · shop · gittem`: tells tabs, history entries and bookmarks apart. */
function useDocumentTitle() {
  const { pathname } = useLocation()
  const project = useHub((s) =>
    Object.keys(s.projects).length > 1
      ? s.projects[currentProjectId(s) ?? ""]?.name
      : undefined
  )
  useEffect(() => {
    document.title = [pageTitle(pathname) ?? "Not found", project, "gittem"]
      .filter(Boolean)
      .join(" · ")
  }, [pathname, project])
}

function Shell() {
  useDocumentTitle()
  const { pathname } = useLocation()
  const [paletteOpen, setPaletteOpen] = useState(false)

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") {
        e.preventDefault()
        setPaletteOpen((o) => !o)
      }
    }
    window.addEventListener("keydown", onKey)
    return () => window.removeEventListener("keydown", onKey)
  }, [])

  useEffect(prefetchPages, [])

  return (
    <SidebarProvider className="min-h-svh">
      <AppSidebar onOpenPalette={() => setPaletteOpen(true)} />
      <SidebarInset className="h-svh min-w-0 bg-transparent p-2 md:pl-0">
        <MobileBar onOpenPalette={() => setPaletteOpen(true)} />
        <PanelGroup>
          <Panel className="min-w-0 flex-1">
            <OfflineBanner />
            {/* The inbox shows them itself. */}
            {pathname !== INBOX.to && <SecretRequests />}
            <main className="gm-scroll flex min-h-0 min-w-0 flex-1 flex-col overflow-x-hidden overflow-y-auto">
              <Suspense fallback={<PageLoading />}>
                <ProjectGate pathname={pathname}>
                  <Routes>
                    <Route path="/" element={<OverviewPage />} />
                    <Route path="/nodes" element={<NodesPage />} />
                    <Route path="/resources" element={<ResourcesPage />} />
                    <Route path="/jobs" element={<JobsPage />} />
                    <Route path="/jobs/:id" element={<JobsPage />} />
                    <Route path="/code" element={<CodeRoute />} />
                    <Route path="/dead-code" element={<DeadCodePage />} />
                    <Route path="/coverage" element={<CoveragePage />} />
                    <Route path="/roadmap" element={<RoadmapPage />} />
                    <Route
                      path="/dependencies"
                      element={<DependenciesPage />}
                    />
                    <Route path="/design" element={<DesignPage />} />
                    <Route path="/services" element={<ServicesPage />} />
                    <Route path="/context" element={<AgentRulesPage />} />
                    <Route path="/intents" element={<IntentsPage />} />
                    <Route path="/intents/:id" element={<IntentsPage />} />
                    <Route path="/inbox" element={<InboxPage />} />
                    <Route path="/agents" element={<AgentsPage />} />
                    <Route path="/agent-evals" element={<AgentEvalsPage />} />
                    <Route path="/memory" element={<MemoryPage />} />
                    <Route path="/health" element={<HealthPage />} />
                    <Route path="/security" element={<SecurityPage />} />
                    <Route path="/benchmarks" element={<BenchmarksPage />} />
                    <Route path="/contracts" element={<ContractsPage />} />
                    <Route path="/promotion" element={<PromotionPage />} />
                    <Route path="/events" element={<EventLogPage />} />
                    <Route
                      path="/environments"
                      element={<EnvironmentsPage />}
                    />
                    <Route
                      path="/observability"
                      element={<ObservabilityPage />}
                    />
                    <Route path="/apps" element={<AppsPage />} />
                    <Route path="/extensions" element={<ExtensionsPage />} />
                    <Route path="/secrets" element={<SecretsPage />} />
                    <Route
                      path="/integrations"
                      element={<IntegrationsPage />}
                    />
                    <Route path="/settings" element={<SettingsPage />} />
                    <Route path="/ci-import" element={<CiImportPage />} />
                    <Route path="/pulls" element={<ForgePage />} />
                    <Route path="/worktrees" element={<WorktreesPage />} />
                    <Route path="/comments" element={<CommentsPage />} />
                    <Route path="/conflicts" element={<ConflictsPage />} />
                    <Route path="/watches" element={<WatchesPage />} />
                    <Route path="/effects" element={<EffectsPage />} />
                    <Route path="/changelog" element={<ChangelogPage />} />
                    <Route path="/ci-wait" element={<CiWaitPage />} />
                    <Route path="/team" element={<TeamPage />} />
                    <Route path="/releases" element={<ReleasesPage />} />
                    <Route path="/telemetry" element={<TelemetryPage />} />
                    <Route path="/ui-tests" element={<UiTestsPage />} />
                    {Object.entries(REDIRECTS).map(([from, to]) => (
                      <Route
                        key={from}
                        path={from}
                        element={<Moved to={to} />}
                      />
                    ))}
                    <Route path="*" element={<NotFoundPage />} />
                  </Routes>
                </ProjectGate>
              </Suspense>
            </main>
          </Panel>
        </PanelGroup>
      </SidebarInset>
      <Notifier />
      <CommandPalette open={paletteOpen} onOpenChange={setPaletteOpen} />
    </SidebarProvider>
  )
}

export function App() {
  const auth = useHub((s) => s.auth)
  const start = useHub((s) => s.start)

  useEffect(() => {
    start()
  }, [start])

  return (
    <TooltipProvider>
      <BrowserRouter>
        {auth === "needs-token" ? <TokenScreen /> : <Shell />}
      </BrowserRouter>
      <Toaster position="bottom-right" />
    </TooltipProvider>
  )
}

export default App

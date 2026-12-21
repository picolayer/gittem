import { Link, useLocation } from "react-router"
import {
  MapIcon,
  MoonIcon,
  PanelLeftCloseIcon,
  PanelLeftOpenIcon,
  SearchIcon,
  SunIcon,
} from "lucide-react"

import {
  Sidebar,
  SidebarContent,
  SidebarFooter,
  SidebarGroup,
  SidebarGroupContent,
  SidebarGroupLabel,
  SidebarHeader,
  SidebarMenu,
  SidebarMenuBadge,
  SidebarMenuButton,
  SidebarMenuItem,
  useSidebar,
} from "@/components/ui/sidebar"
import { Kbd } from "@/components/ui/kbd"
import { useTheme } from "@/components/theme-provider"
import { useHub } from "@/api/store"
import { useAttention } from "@/api/use-attention"
import { useShowPreviews } from "@/lib/prefs"
import { HOME, NAV, ROADMAP, ALL_ROADMAP, type NavItem } from "@/nav"
import { LogoMark, WordmarkSvg } from "./logo"
import { SidebarProjectSwitcher } from "./projects"
import { cn } from "@/lib/utils"

/** Logo and the collapse button on one row. Collapsed, the logo turns into the open button on hover. */
function SidebarTop() {
  const { state, toggleSidebar } = useSidebar()
  const collapsed = state === "collapsed"
  return (
    <SidebarHeader
      data-drag
      data-slot="sidebar-top"
      className="h-12 flex-row items-center justify-between gap-2 px-3 py-0 group-data-[collapsible=icon]:justify-center group-data-[collapsible=icon]:px-2"
    >
      {collapsed ? (
        <button
          type="button"
          onClick={toggleSidebar}
          aria-label="Open sidebar"
          title="Open sidebar"
          className="group/open relative flex size-8 items-center justify-center rounded-md outline-hidden hover:bg-sidebar-accent focus-visible:ring-2 focus-visible:ring-sidebar-ring"
        >
          <LogoMark className="size-6 group-hover/open:hidden group-focus-visible/open:hidden" />
          <PanelLeftOpenIcon className="hidden size-4 text-sidebar-foreground/80 group-hover/open:block group-focus-visible/open:block" />
        </button>
      ) : (
        <>
          <Link
            to="/"
            className="flex min-w-0 items-center rounded-md outline-hidden focus-visible:ring-2 focus-visible:ring-sidebar-ring"
            aria-label="gittem home"
          >
            <WordmarkSvg className="h-[22px] self-center" />
          </Link>
          <button
            type="button"
            onClick={toggleSidebar}
            aria-label="Close sidebar"
            title="Close sidebar (⌘B)"
            className="flex size-7 items-center justify-center rounded-md text-sidebar-foreground/75 outline-hidden hover:bg-sidebar-accent hover:text-sidebar-foreground focus-visible:ring-2 focus-visible:ring-sidebar-ring"
          >
            <PanelLeftCloseIcon className="size-4" />
          </button>
        </>
      )}
    </SidebarHeader>
  )
}

function SearchButton({ onOpenPalette }: { onOpenPalette: () => void }) {
  return (
    <SidebarMenu className="px-2">
      <SidebarMenuItem>
        <SidebarMenuButton
          onClick={onOpenPalette}
          tooltip="Search (⌘K)"
          className="bg-sidebar-accent/60 text-[13px] text-sidebar-foreground/70 hover:bg-sidebar-accent"
        >
          <SearchIcon />
          <span className="flex-1 truncate">Search</span>
          <Kbd className="group-data-[collapsible=icon]:hidden">⌘K</Kbd>
        </SidebarMenuButton>
      </SidebarMenuItem>
    </SidebarMenu>
  )
}

function ThemeToggle() {
  const { theme, setTheme } = useTheme()
  const dark =
    theme === "dark" ||
    (theme === "system" && document.documentElement.classList.contains("dark"))
  return (
    <SidebarMenuItem>
      <SidebarMenuButton
        data-theme-toggle
        onClick={() => setTheme(dark ? "light" : "dark")}
        tooltip={dark ? "Light mode" : "Dark mode"}
        className="text-[13px] text-sidebar-foreground/80"
      >
        {dark ? <SunIcon /> : <MoonIcon />}
        <span>{dark ? "Light mode" : "Dark mode"}</span>
      </SidebarMenuButton>
    </SidebarMenuItem>
  )
}

type Tone = "muted" | "warn" | "bad"

/** A count next to a page in the sidebar, and what it counts. */
interface NavBadge {
  n: number
  tone: Tone
  title: string
}

const TONE: Record<Tone, string> = {
  muted: "text-sidebar-foreground/75",
  warn: "text-amber-600 dark:text-amber-400",
  bad: "text-red-600 dark:text-red-400",
}

function NavLink({
  item,
  active,
  badge,
}: {
  item: NavItem
  active: boolean
  badge?: { n: number; tone: Tone; title: string } | null
}) {
  return (
    <SidebarMenuItem>
      <SidebarMenuButton
        isActive={active}
        tooltip={item.title}
        render={<Link to={item.to} />}
        className={cn(
          "text-[13px]",
          item.preview && "text-sidebar-foreground/70"
        )}
      >
        <item.icon />
        <span>{item.title}</span>
      </SidebarMenuButton>
      {badge && badge.n > 0 && (
        <SidebarMenuBadge
          title={badge.title}
          className={cn("font-mono text-[11px] tabular-nums", TONE[badge.tone])}
        >
          {badge.n.toLocaleString()}
        </SidebarMenuBadge>
      )}
    </SidebarMenuItem>
  )
}

export function AppSidebar({ onOpenPalette }: { onOpenPalette: () => void }) {
  const { pathname } = useLocation()
  const showPreviews = useShowPreviews()
  const attention = useAttention()
  const onlineNodes = useHub(
    (s) => Object.values(s.nodes).filter((n) => n.status === "online").length
  )
  const runningJobs = useHub(
    (s) =>
      Object.values(s.jobs).filter(
        (j) => j.status === "running" || j.status === "queued"
      ).length
  )
  const activeWorktrees = useHub((s) => s.activeWorktrees)

  const isActive = (to: string) =>
    to === "/"
      ? pathname === "/"
      : pathname === to || pathname.startsWith(to + "/")

  /** Neutral counts say how much is going on; amber and red ones say something needs you. */
  const badge = (to: string): NavBadge | null => {
    const a = attention
    switch (to) {
      case "/nodes":
        return { n: onlineNodes, tone: "muted", title: "online" }
      case "/jobs":
        return { n: runningJobs, tone: "muted", title: "running" }
      case "/worktrees":
        return {
          n: activeWorktrees,
          tone: "muted",
          title: "being edited now",
        }
      case "/pulls":
        return a?.pulls
          ? {
              n: a.pulls.failing,
              tone: "bad",
              title: "open pull requests with failing checks",
            }
          : null
      case "/conflicts":
        return a?.conflicts
          ? {
              n: a.conflicts.high,
              tone: "warn",
              title: "likely conflicts",
            }
          : null
      case "/team":
        if (!a?.team || a.team.peers === 0) return null
        return a.team.unread > 0
          ? { n: a.team.unread, tone: "warn", title: "unread messages" }
          : {
              n: a.team.online,
              tone: "muted",
              title: "teammates online",
            }
      case "/watches":
        return a
          ? { n: a.watches.active, tone: "muted", title: "watching" }
          : null
      case "/context":
        return a?.context
          ? {
              n: a.context.stale + a.context.inconsistent,
              tone: "warn",
              title: "stale or inconsistent rules",
            }
          : null
      default:
        return null
    }
  }

  return (
    <Sidebar collapsible="icon" variant="inset">
      <SidebarTop />
      <SearchButton onOpenPalette={onOpenPalette} />
      <SidebarContent>
        <SidebarGroup className="pb-0">
          <SidebarMenu>
            <NavLink item={HOME} active={isActive("/")} />
          </SidebarMenu>
        </SidebarGroup>
        {NAV.map((group) => (
          <SidebarGroup key={group.label}>
            <SidebarGroupLabel
              title={group.hint}
              className="text-[11px] font-medium text-sidebar-foreground/75"
            >
              {group.label}
            </SidebarGroupLabel>
            <SidebarGroupContent>
              <SidebarMenu>
                {group.items.map((item) => (
                  <NavLink
                    key={item.to}
                    item={item}
                    active={isActive(item.to)}
                    badge={badge(item.to)}
                  />
                ))}
                {group.label === "System" && (
                  <NavLink
                    item={{
                      title: "Roadmap",
                      to: "/roadmap",
                      icon: MapIcon,
                      preview: true,
                    }}
                    active={isActive("/roadmap")}
                    badge={{
                      n: ALL_ROADMAP.length,
                      tone: "muted",
                      title: "planned areas, with preview pages",
                    }}
                  />
                )}
              </SidebarMenu>
            </SidebarGroupContent>
          </SidebarGroup>
        ))}
        {showPreviews &&
          ROADMAP.map((group) => (
            <SidebarGroup key={group.label}>
              <SidebarGroupLabel className="text-[11px] font-medium text-sidebar-foreground/75">
                {group.label}
                <span className="ml-auto rounded border border-sidebar-border px-1 py-px text-[9px] font-medium tracking-wider text-sidebar-foreground/75 uppercase">
                  preview
                </span>
              </SidebarGroupLabel>
              <SidebarGroupContent>
                <SidebarMenu>
                  {group.items.map((item) => (
                    <NavLink
                      key={item.to}
                      item={item}
                      active={isActive(item.to)}
                    />
                  ))}
                </SidebarMenu>
              </SidebarGroupContent>
            </SidebarGroup>
          ))}
      </SidebarContent>
      <SidebarFooter>
        <SidebarMenu>
          <ThemeToggle />
          <SidebarProjectSwitcher />
        </SidebarMenu>
      </SidebarFooter>
    </Sidebar>
  )
}

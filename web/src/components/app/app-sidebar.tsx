import { useEffect, useRef } from "react"
import { Link, useLocation } from "react-router"
import {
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
import { isUnread, useInbox } from "@/api/use-inbox"
import { useShowPreviews } from "@/lib/prefs"
import {
  ALL_ROADMAP,
  HOME,
  INBOX,
  NAV,
  ROADMAP_PAGE,
  type NavItem,
} from "@/nav"
import { LogoMark, WordmarkSvg } from "./logo"
import { SidebarProjectSwitcher } from "./projects"
import { cn } from "@/lib/utils"
import { Pressable } from "@/components/ui/pressable"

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
        <Pressable
          onClick={toggleSidebar}
          aria-label="Open sidebar"
          title="Open sidebar"
          className="group/open relative flex size-8 items-center justify-center rounded-md outline-hidden hover:bg-sidebar-accent focus-visible:ring-2 focus-visible:ring-sidebar-ring"
        >
          <LogoMark className="size-6 group-hover/open:hidden group-focus-visible/open:hidden" />
          <PanelLeftOpenIcon className="hidden size-4 text-sidebar-foreground/80 group-hover/open:block group-focus-visible/open:block" />
        </Pressable>
      ) : (
        <>
          <Link
            to="/"
            className="flex min-w-0 items-center rounded-md outline-hidden focus-visible:ring-2 focus-visible:ring-sidebar-ring"
            aria-label="gittem home"
          >
            <WordmarkSvg className="h-[22px] self-center" />
          </Link>
          <Pressable
            onClick={toggleSidebar}
            aria-label="Close sidebar"
            title="Close sidebar (⌘B)"
            className="flex size-7 items-center justify-center rounded-md text-sidebar-foreground/75 outline-hidden hover:bg-sidebar-accent hover:text-sidebar-foreground focus-visible:ring-2 focus-visible:ring-sidebar-ring"
          >
            <PanelLeftCloseIcon className="size-4" />
          </Pressable>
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
  warn: "text-warning",
  bad: "text-destructive",
}

function NavLink({
  item,
  active,
  badge,
}: {
  item: NavItem
  active: boolean
  badge?: NavBadge | null
}) {
  const row = useRef<HTMLLIElement>(null)
  // A page opened by its URL, ⌘K or a card can be below the fold of the list.
  useEffect(() => {
    if (active) row.current?.scrollIntoView({ block: "nearest" })
  }, [active])
  return (
    <SidebarMenuItem ref={row} className="scroll-my-10">
      <SidebarMenuButton
        isActive={active}
        tooltip={item.title}
        render={<Link to={item.to} />}
        className={cn(
          "text-[13px] md:h-7",
          item.preview && "text-sidebar-foreground/70"
        )}
      >
        <item.icon />
        <span>{item.title}</span>
        {item.preview && (
          <span className="ml-auto rounded border border-sidebar-border px-1 py-px text-[9px] font-medium tracking-wider text-sidebar-foreground/75 uppercase group-data-[collapsible=icon]:hidden">
            preview
          </span>
        )}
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
  const unread = useInbox((s) => s.items?.filter(isUnread).length ?? 0)
  const urgent = useInbox((s) =>
    s.items?.some((i) => isUnread(i) && i.priority === "urgent")
  )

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
      {/* The bottom edge fades, so it shows when there is more below. Collapsed to icons it still
          scrolls: on a short window the last groups don't fit. */}
      <SidebarContent className="mask-b-from-[calc(100%-2.5rem)] pb-10 group-data-[collapsible=icon]:overflow-y-auto">
        <SidebarGroup className="py-1">
          <SidebarMenu>
            <NavLink item={HOME} active={isActive("/")} />
            <NavLink
              item={INBOX}
              active={isActive(INBOX.to)}
              badge={{
                n: unread,
                tone: urgent ? "bad" : "warn",
                title: "unread: something needs you",
              }}
            />
          </SidebarMenu>
        </SidebarGroup>
        {NAV.map((group) => (
          <SidebarGroup key={group.label} className="py-1">
            <SidebarGroupLabel
              title={group.hint}
              className="gm-label h-6 text-[10px] group-data-[collapsible=icon]:-mt-6"
            >
              {group.label}
            </SidebarGroupLabel>
            <SidebarGroupContent>
              <SidebarMenu>
                {group.items
                  .filter((item) => showPreviews || !item.preview)
                  .map((item) => (
                    <NavLink
                      key={item.to}
                      item={item}
                      active={isActive(item.to)}
                      badge={badge(item.to)}
                    />
                  ))}
                {group === NAV.at(-1) && (
                  <NavLink
                    item={ROADMAP_PAGE}
                    active={isActive(ROADMAP_PAGE.to)}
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

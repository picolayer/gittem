import { useState } from "react"
import {
  BookOpenIcon,
  ExternalLinkIcon,
  FileCode2Icon,
  GitPullRequestIcon,
  LogOutIcon,
} from "lucide-react"
import { toast } from "sonner"
import { Link } from "react-router"

import { useHub } from "@/api/store"
import { CodeView } from "@/components/app/code-view"
import { Mono, Page, PageHeader, SectionTitle } from "@/components/app/page"
import {
  PreviewBadge,
  PreviewBanner,
  PreviewOnly,
} from "@/components/app/preview"
import { CopyBlock } from "@/components/app/copy"
import { GithubUsageCard } from "@/components/app/github-usage"
import { MemoryCard } from "@/components/app/memory-card"
import { SettingsFilesCard } from "@/components/app/settings-files-card"
import { Label } from "@/components/ui/label"
import { Switch } from "@/components/ui/switch"
import { useTheme } from "@/components/theme-provider"
import { askToNotify, canNotify } from "@/lib/notify"
import { usePrefs } from "@/lib/prefs"
import { getToken } from "@/api/token"
import { Button } from "@/components/ui/button"
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card"
import { GithubIcon } from "@/components/app/brand-icons"
import { SOURCE_URL, VISION_URL } from "@/nav"
import { cn } from "@/lib/utils"
import { CONFIG_FILES } from "@/mock/platform"
import { Pressable } from "@/components/ui/pressable"

/** Off until turned on, and the browser asks too. */
function NotifySetting() {
  const on = usePrefs((p) => p.notify)
  const setOn = usePrefs((p) => p.setNotify)
  const possible = canNotify()
  const blocked = possible && Notification.permission === "denied"
  const change = async (v: boolean) => {
    if (v && !(await askToNotify())) {
      toast.error("This browser blocks notifications", {
        description: "Allow them for this address in the browser's settings.",
      })
      return
    }
    setOn(v)
  }
  return (
    <Label className="flex cursor-pointer items-start justify-between gap-4 font-normal">
      <span className="flex flex-col gap-0.5">
        <span>Desktop notifications</span>
        <span className="text-xs text-muted-foreground">
          {!possible
            ? "This browser can't show them here: they need https or localhost."
            : blocked
              ? "Blocked for this address in the browser's settings."
              : "Only for what is urgent in the Inbox: an agent waiting for your approval, a service that died, a full disk. Shown while a gittem tab is open."}
        </span>
      </span>
      <Switch
        checked={on && possible && !blocked}
        disabled={!possible}
        onCheckedChange={(v) => void change(v)}
      />
    </Label>
  )
}

export function SettingsPage() {
  const hub = useHub((s) => s.hub)
  const signOut = useHub((s) => s.signOut)
  const { theme, setTheme } = useTheme()
  const showPreviews = usePrefs((p) => p.showPreviews)
  const setShowPreviews = usePrefs((p) => p.setShowPreviews)
  const [active, setActive] = useState(CONFIG_FILES[0].name)
  const file = CONFIG_FILES.find((f) => f.name === active) ?? CONFIG_FILES[0]

  return (
    <Page>
      <PageHeader title="Settings" />
      <Card size="sm">
        <CardHeader>
          <CardTitle>Hub</CardTitle>
          <CardDescription>Live values from this hub.</CardDescription>
        </CardHeader>
        <CardContent className="grid grid-cols-2 gap-3 text-sm md:grid-cols-4">
          {[
            ["Name", hub?.name ?? "—"],
            ["Version", hub ? `v${hub.version}` : "—"],
            ["Repo", hub?.repo?.path ?? "—"],
            ["Token", hub?.token_hint ? `…${hub.token_hint}` : "—"],
          ].map(([k, v]) => (
            <div key={k} className="rounded-lg border bg-muted/30 px-3 py-2">
              <div className="text-xs text-muted-foreground">{k}</div>
              <div className="truncate font-mono text-[13px]">{v}</div>
            </div>
          ))}
        </CardContent>
      </Card>
      <div className="grid gap-4 md:grid-cols-2">
        <Card size="sm">
          <CardHeader>
            <CardTitle>Appearance</CardTitle>
          </CardHeader>
          <CardContent className="flex flex-col gap-4 text-sm">
            <div className="flex items-center justify-between gap-4">
              <span>Theme</span>
              <div className="flex gap-1 rounded-lg border p-0.5">
                {(["light", "dark", "system"] as const).map((t) => (
                  <Pressable
                    key={t}
                    aria-pressed={theme === t}
                    onClick={() => setTheme(t)}
                    className={cn(
                      "rounded-md px-2.5 py-1 text-xs capitalize",
                      theme === t
                        ? "bg-muted font-medium text-foreground"
                        : "text-muted-foreground hover:text-foreground"
                    )}
                  >
                    {t}
                  </Pressable>
                ))}
              </div>
            </div>
            <Label className="flex cursor-pointer items-start justify-between gap-4 font-normal">
              <span className="flex flex-col gap-0.5">
                <span>Show previews</span>
                <span className="text-xs text-muted-foreground">
                  Roadmap pages with sample data in the sidebar, and planned
                  controls on real pages. Off: everything on screen works.
                </span>
              </span>
              <Switch
                checked={showPreviews}
                onCheckedChange={(v) => setShowPreviews(v)}
              />
            </Label>
            <NotifySetting />
          </CardContent>
        </Card>
        <Card size="sm">
          <CardHeader>
            <CardTitle>Connect a coding agent</CardTitle>
            <CardDescription>
              Agents use this hub through MCP: code search, conflicts, agent
              context, watches. Run once per machine.
            </CardDescription>
          </CardHeader>
          <CardContent>
            <CopyBlock
              secret={getToken()}
              text={`claude mcp add gittem -- gm mcp --hub ${location.origin} --token ${getToken() ?? "<token>"}`}
            />
          </CardContent>
        </Card>
        <Card size="sm">
          <CardHeader>
            <CardTitle>This browser</CardTitle>
            <CardDescription>
              Signed in to this hub with its access token
              {hub?.token_hint ? ` (…${hub.token_hint})` : ""}. Signing out
              forgets the token here; the hub and its nodes keep running.
            </CardDescription>
          </CardHeader>
          <CardContent>
            <Button variant="outline" size="sm" onClick={signOut}>
              <LogOutIcon /> Sign out
            </Button>
          </CardContent>
        </Card>
        <MemoryCard />
        <SettingsFilesCard />
        <GithubUsageCard />
        <Card size="sm">
          <CardHeader>
            <CardTitle>Links</CardTitle>
            <CardDescription>
              GitHub stays your origin; gittem mirrors its pull requests, CI/CD,
              issues and projects.
            </CardDescription>
          </CardHeader>
          <CardContent className="flex flex-col gap-1 text-sm">
            <Link
              to="/pulls"
              className="flex items-center gap-2 rounded-md px-2 py-1.5 hover:bg-muted"
            >
              <GitPullRequestIcon className="size-4 text-muted-foreground" />{" "}
              Pull requests, mirrored from GitHub
            </Link>
            <a
              href={VISION_URL}
              target="_blank"
              rel="noreferrer"
              className="flex items-center gap-2 rounded-md px-2 py-1.5 hover:bg-muted"
            >
              <BookOpenIcon className="size-4 text-muted-foreground" /> Docs &
              vision
              <ExternalLinkIcon className="ml-auto size-3 text-muted-foreground" />
            </a>
            <a
              href={SOURCE_URL}
              target="_blank"
              rel="noreferrer"
              className="flex items-center gap-2 rounded-md px-2 py-1.5 hover:bg-muted"
            >
              <GithubIcon className="size-4 text-muted-foreground" />{" "}
              <Mono>picolayer/gittem</Mono>
              <ExternalLinkIcon className="ml-auto size-3 text-muted-foreground" />
            </a>
          </CardContent>
        </Card>
      </div>
      <PreviewOnly>
        <PreviewBanner>
          These files show the planned config surface; the demo hub doesn't read
          them yet.
        </PreviewBanner>
        <SectionTitle>.gittem/</SectionTitle>
        <div className="grid gap-4 lg:grid-cols-[260px_1fr]">
          <div className="flex flex-col gap-1">
            {CONFIG_FILES.map((f) => (
              <Pressable
                key={f.name}
                onClick={() => setActive(f.name)}
                className={cn(
                  "flex items-start gap-2.5 rounded-lg border border-transparent px-3 py-2 text-left transition-colors hover:bg-muted",
                  active === f.name && "border-border bg-card shadow-xs"
                )}
              >
                <FileCode2Icon className="mt-0.5 size-4 shrink-0 text-primary" />
                <div>
                  <div className="font-mono text-sm">{f.name}</div>
                  <div className="text-xs text-muted-foreground">{f.about}</div>
                </div>
              </Pressable>
            ))}
          </div>
          <Card className="overflow-hidden py-0">
            <div className="flex items-center gap-2 border-b px-4 py-2.5 text-sm">
              <Mono>.gittem/{file.name}</Mono>
              <PreviewBadge className="ml-auto" />
            </div>
            <CodeView content={file.yaml.trimEnd()} className="py-3" />
          </Card>
        </div>
      </PreviewOnly>
    </Page>
  )
}

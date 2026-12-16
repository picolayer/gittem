// gittem component gallery. Generated into the app's node_modules/.gittem/preview and served by the
// app's own Vite (its config, aliases, Tailwind and global CSS), so what renders here is exactly
// what the app renders. Query: ?theme=light|dark&only=Button,Card
import * as React from "react"
import { createRoot } from "react-dom/client"
import { COMPONENTS, type Entry } from "./components"

type M = Record<string, any>
type Recipe = (m: M, all: Record<string, M>) => React.ReactNode

const S = {
  section: { padding: "20px 24px", borderBottom: "1px solid color-mix(in oklab, currentColor 12%, transparent)" },
  head: { display: "flex", alignItems: "baseline", gap: 10, marginBottom: 14 },
  name: { fontWeight: 600, fontSize: 14 },
  path: { fontFamily: "ui-monospace, monospace", fontSize: 11, opacity: 0.55 },
  row: { display: "flex", flexWrap: "wrap" as const, alignItems: "center", gap: 10, marginBottom: 10 },
  label: { fontFamily: "ui-monospace, monospace", fontSize: 10.5, opacity: 0.5, width: 92, flexShrink: 0 },
  cell: { display: "flex", flexDirection: "column" as const, alignItems: "flex-start", gap: 4 },
  tiny: { fontFamily: "ui-monospace, monospace", fontSize: 10, opacity: 0.45 },
  err: { fontFamily: "ui-monospace, monospace", fontSize: 11, opacity: 0.6, padding: "6px 8px", border: "1px dashed currentColor", borderRadius: 6 },
}

class Boundary extends React.Component<{ children: React.ReactNode }, { error?: string }> {
  state: { error?: string } = {}
  static getDerivedStateFromError(e: unknown) {
    return { error: e instanceof Error ? e.message : String(e) }
  }
  render() {
    if (this.state.error) return <div style={S.err}>Needs props or context to render: {this.state.error.slice(0, 160)}</div>
    return this.props.children
  }
}

const icon = <svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5"><path d="M8 3v10M3 8h10" /></svg>

const ui = (all: Record<string, M>, file: string) => Object.entries(all).find(([p]) => new RegExp(`(^|/)${file}\\.[jt]sx?$`).test(p))?.[1] ?? {}

// Hand-written compositions for the usual primitives (shadcn/ui names, Radix or Base UI).
const RECIPES: Record<string, Recipe> = {
  Input: (m) => (
    <div style={S.row}>
      <m.Input placeholder="you@example.com" style={{ width: 220 }} />
      <m.Input placeholder="Disabled" disabled style={{ width: 160 }} />
      <m.Input defaultValue="Invalid" aria-invalid style={{ width: 160 }} />
    </div>
  ),
  Textarea: (m) => <m.Textarea placeholder="Write a message…" style={{ width: 320 }} />,
  Checkbox: (m) => (
    <div style={S.row}>
      <m.Checkbox defaultChecked /> <m.Checkbox /> <m.Checkbox disabled />
    </div>
  ),
  Switch: (m) => (
    <div style={S.row}>
      <m.Switch defaultChecked /> <m.Switch /> <m.Switch disabled />
    </div>
  ),
  Label: (m) => <m.Label>Email address</m.Label>,
  Separator: (m) => <div style={{ width: 320 }}><m.Separator /></div>,
  Skeleton: (m) => (
    <div style={{ display: "grid", gap: 8 }}>
      <m.Skeleton className="h-4 w-60" />
      <m.Skeleton className="h-4 w-40" />
    </div>
  ),
  Progress: (m) => <div style={{ width: 320 }}><m.Progress value={62} /></div>,
  Kbd: (m) => (
    <div style={S.row}>
      <m.Kbd>⌘</m.Kbd>
      <m.Kbd>K</m.Kbd>
      {m.KbdGroup && <m.KbdGroup><m.Kbd>Ctrl</m.Kbd><m.Kbd>Shift</m.Kbd><m.Kbd>P</m.Kbd></m.KbdGroup>}
    </div>
  ),
  Avatar: (m) => (
    <div style={S.row}>
      <m.Avatar><m.AvatarFallback>GT</m.AvatarFallback></m.Avatar>
      <m.Avatar><m.AvatarFallback>AB</m.AvatarFallback></m.Avatar>
    </div>
  ),
  Card: (m) => (
    <m.Card style={{ width: 340 }}>
      <m.CardHeader>
        <m.CardTitle>Deploy preview</m.CardTitle>
        <m.CardDescription>Build 1842 finished in 48 s.</m.CardDescription>
      </m.CardHeader>
      <m.CardContent>3 checks passed, 1 skipped.</m.CardContent>
      {m.CardFooter && <m.CardFooter>Updated just now</m.CardFooter>}
    </m.Card>
  ),
  Alert: (m) => (
    <div style={{ display: "grid", gap: 10, width: 420 }}>
      <m.Alert>
        <m.AlertTitle>Heads up</m.AlertTitle>
        <m.AlertDescription>The index is rebuilding; results may be partial.</m.AlertDescription>
      </m.Alert>
      <m.Alert variant="destructive">
        <m.AlertTitle>Build failed</m.AlertTitle>
        <m.AlertDescription>2 tests failed in tests/test_cart.py.</m.AlertDescription>
      </m.Alert>
    </div>
  ),
  Tabs: (m) => (
    <m.Tabs defaultValue="overview" style={{ width: 360 }}>
      <m.TabsList>
        <m.TabsTrigger value="overview">Overview</m.TabsTrigger>
        <m.TabsTrigger value="jobs">Jobs</m.TabsTrigger>
        <m.TabsTrigger value="settings">Settings</m.TabsTrigger>
      </m.TabsList>
      <m.TabsContent value="overview" style={{ padding: "10px 2px", fontSize: 13 }}>Overview content</m.TabsContent>
      <m.TabsContent value="jobs" style={{ padding: "10px 2px", fontSize: 13 }}>Jobs content</m.TabsContent>
      <m.TabsContent value="settings" style={{ padding: "10px 2px", fontSize: 13 }}>Settings content</m.TabsContent>
    </m.Tabs>
  ),
  DropdownMenu: (m, all) => {
    const B = ui(all, "button").Button
    return (
      <m.DropdownMenu>
        <m.DropdownMenuTrigger {...(B ? { render: <B variant="outline" /> } : {})}>Open menu</m.DropdownMenuTrigger>
        <m.DropdownMenuContent>
          {m.DropdownMenuGroup ? (
            <m.DropdownMenuGroup>
              <m.DropdownMenuLabel>Project</m.DropdownMenuLabel>
              <m.DropdownMenuItem>Open<m.DropdownMenuShortcut>⌘O</m.DropdownMenuShortcut></m.DropdownMenuItem>
              <m.DropdownMenuItem>Rename</m.DropdownMenuItem>
            </m.DropdownMenuGroup>
          ) : (
            <m.DropdownMenuItem>Open</m.DropdownMenuItem>
          )}
          <m.DropdownMenuSeparator />
          <m.DropdownMenuItem variant="destructive">Delete</m.DropdownMenuItem>
        </m.DropdownMenuContent>
      </m.DropdownMenu>
    )
  },
  Select: (m) => {
    const items = [
      { label: "Production", value: "prod" },
      { label: "Staging", value: "staging" },
      { label: "Preview", value: "preview" },
    ]
    return (
      <m.Select defaultValue="staging" items={items}>
        <m.SelectTrigger style={{ width: 200 }}>
          <m.SelectValue />
        </m.SelectTrigger>
        <m.SelectContent>
          {items.map((i) => <m.SelectItem key={i.value} value={i.value}>{i.label}</m.SelectItem>)}
        </m.SelectContent>
      </m.Select>
    )
  },
  Tooltip: (m, all) => {
    const B = ui(all, "button").Button
    const P = m.TooltipProvider ?? React.Fragment
    return (
      <P>
        <m.Tooltip>
          <m.TooltipTrigger {...(B ? { render: <B variant="outline" /> } : {})}>Hover me</m.TooltipTrigger>
          <m.TooltipContent>Runs only the affected tests</m.TooltipContent>
        </m.Tooltip>
      </P>
    )
  },
  Dialog: (m, all) => {
    const B = ui(all, "button").Button
    return (
      <m.Dialog>
        <m.DialogTrigger {...(B ? { render: <B variant="outline" /> } : {})}>Open dialog</m.DialogTrigger>
        <m.DialogContent>
          <m.DialogHeader>
            <m.DialogTitle>Rename project</m.DialogTitle>
            <m.DialogDescription>Agents and nodes see the new name at once.</m.DialogDescription>
          </m.DialogHeader>
          {m.DialogFooter && <m.DialogFooter>{B ? <B>Save</B> : "Save"}</m.DialogFooter>}
        </m.DialogContent>
      </m.Dialog>
    )
  },
  Sheet: (m, all) => {
    const B = ui(all, "button").Button
    return (
      <m.Sheet>
        <m.SheetTrigger {...(B ? { render: <B variant="outline" /> } : {})}>Open sheet</m.SheetTrigger>
        <m.SheetContent>
          <m.SheetHeader>
            <m.SheetTitle>tar 7.5.24</m.SheetTitle>
            <m.SheetDescription>22 advisories, fixed in 8.0.2.</m.SheetDescription>
          </m.SheetHeader>
        </m.SheetContent>
      </m.Sheet>
    )
  },
  Table: (m) => (
    <m.Table style={{ width: 420 }}>
      <m.TableHeader>
        <m.TableRow><m.TableHead>Package</m.TableHead><m.TableHead>Version</m.TableHead><m.TableHead>License</m.TableHead></m.TableRow>
      </m.TableHeader>
      <m.TableBody>
        <m.TableRow><m.TableCell>react</m.TableCell><m.TableCell>19.2.0</m.TableCell><m.TableCell>MIT</m.TableCell></m.TableRow>
        <m.TableRow><m.TableCell>tokio</m.TableCell><m.TableCell>1.48.0</m.TableCell><m.TableCell>MIT</m.TableCell></m.TableRow>
      </m.TableBody>
    </m.Table>
  ),
  Empty: (m) => (
    <m.Empty style={{ width: 360 }}>
      <m.EmptyHeader>
        <m.EmptyTitle>No jobs yet</m.EmptyTitle>
        <m.EmptyDescription>Run one from the command palette.</m.EmptyDescription>
      </m.EmptyHeader>
    </m.Empty>
  ),
  ScrollArea: (m) => (
    <m.ScrollArea style={{ height: 96, width: 240 }} className="rounded-md border">
      <div style={{ padding: 10, fontSize: 12, lineHeight: "20px" }}>{Array.from({ length: 12 }, (_, i) => <div key={i}>Line {i + 1}</div>)}</div>
    </m.ScrollArea>
  ),
}

// Components that need an app around them (providers, layout shells): listed, not rendered.
const SKIP = new Set(["Sidebar", "Toaster", "Command", "CommandDialog", "SidebarProvider"])

function childFor(option: string, name: string) {
  return /icon/i.test(option) ? icon : option === "default" ? name : option
}

function Variants({ e, m }: { e: Entry; m: M }) {
  const C = m[e.name]
  if (!C) return <div style={S.err}>{e.name} isn’t exported</div>
  if (e.variants.length === 0) return <Boundary><C>{e.name}</C></Boundary>
  return (
    <>
      {e.variants.map((g) => (
        <div key={g.name} style={S.row}>
          <span style={S.label}>{g.name}</span>
          {g.options.map((o) => (
            <div key={o} style={S.cell}>
              <Boundary><C {...{ [g.name]: o }}>{childFor(o, e.name)}</C></Boundary>
              <span style={S.tiny}>{o}{g.default === o ? " ·default" : ""}</span>
            </div>
          ))}
        </div>
      ))}
    </>
  )
}

function Tile({ e }: { e: Entry }) {
  const m = e.mod as M
  const all = Object.fromEntries(COMPONENTS.map((c) => [c.path, c.mod as M]))
  const recipe = RECIPES[e.name]
  return (
    <section style={S.section} id={e.name}>
      <div style={S.head}>
        <span style={S.name}>{e.name}</span>
        <span style={S.path}>{e.path}</span>
        {e.parts.length > 0 && <span style={S.tiny}>+ {e.parts.slice(0, 8).join(", ")}{e.parts.length > 8 ? "…" : ""}</span>}
      </div>
      {SKIP.has(e.name) ? (
        <div style={S.tiny}>Needs the app shell around it (a provider or layout): not rendered here.</div>
      ) : (
        <>
          {e.variants.length > 0 && !recipe && <Variants e={e} m={m} />}
          {recipe && <Boundary>{recipe(m, all)}</Boundary>}
          {!recipe && e.variants.length === 0 && <Boundary>{React.createElement(m[e.name], {}, e.name)}</Boundary>}
        </>
      )}
    </section>
  )
}

function Gallery() {
  const q = new URLSearchParams(location.search)
  const only = q.get("only")?.split(",").filter(Boolean)
  const kinds = (q.get("kind") ?? "primitive").split(",")
  const list = COMPONENTS.filter((c) => (only ? only.includes(c.name) : kinds.includes(c.kind)))
  React.useEffect(() => {
    const theme = q.get("theme")
    document.documentElement.classList.toggle("dark", theme === "dark")
    document.documentElement.style.colorScheme = theme === "dark" ? "dark" : "light"
    const onMsg = (ev: MessageEvent) => {
      if (ev.data?.type === "gittem:theme") document.documentElement.classList.toggle("dark", ev.data.theme === "dark")
    }
    addEventListener("message", onMsg)
    return () => removeEventListener("message", onMsg)
  }, [])
  if (list.length === 0) return <div style={{ padding: 24, ...S.path }}>No components match.</div>
  return <main className="bg-background text-foreground" style={{ minHeight: "100vh" }}>{list.map((e) => <Tile key={e.path} e={e} />)}</main>
}

createRoot(document.getElementById("root")!).render(<Gallery />)

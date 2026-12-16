import { useState } from "react"
import { Link } from "react-router"
import { AnchorIcon, BrainIcon, CheckIcon, PlusIcon, XIcon } from "lucide-react"

import { Avatar, Pill } from "@/components/app/mock-ui"
import { Mono, Page, PageHeader } from "@/components/app/page"
import {
  PreviewBadge,
  PreviewBanner,
  soon,
  SoonButton,
} from "@/components/app/preview"
import { Button } from "@/components/ui/button"
import { Card, CardContent } from "@/components/ui/card"
import { cn } from "@/lib/utils"
import { MEMORY, type MemoryType } from "@/mock/work"

const TYPE_CLS: Record<MemoryType, string> = {
  decision: "border-primary/30 bg-primary/10 text-primary",
  fact: "border-info/30 bg-info/10 text-info",
  handoff: "border-chart-2/30 bg-chart-2/10 text-chart-2",
  finding: "border-warning/30 bg-warning/10 text-warning",
  lesson: "border-chart-4/30 bg-chart-4/10 text-chart-4",
}

export function MemoryPage() {
  const [filter, setFilter] = useState<MemoryType | "all">("all")
  const items = MEMORY.filter((m) => filter === "all" || m.type === filter)

  return (
    <Page>
      <PageHeader
        icon={BrainIcon}
        title="Memory"
        badge={<PreviewBadge />}
        description="Structured team memory instead of comments. Typed records anchored to symbols, proposed by agents or humans, accepted before they steer future work."
        actions={
          <SoonButton feature="Writing memory records" variant="default">
            <PlusIcon /> New record
          </SoonButton>
        }
      />
      <PreviewBanner>
        Agents get relevant records automatically when they touch an anchored
        symbol.
      </PreviewBanner>
      <div className="flex flex-wrap gap-1.5">
        {(
          ["all", "decision", "fact", "handoff", "finding", "lesson"] as const
        ).map((t) => (
          <Button
            key={t}
            size="sm"
            variant={filter === t ? "default" : "outline"}
            onClick={() => setFilter(t)}
            className="capitalize"
          >
            {t}
          </Button>
        ))}
      </div>
      <div className="grid gap-3 lg:grid-cols-2">
        {items.map((m) => (
          <Card key={m.id} size="sm">
            <CardContent className="flex flex-col gap-2">
              <div className="flex items-center gap-2">
                <span
                  className={cn(
                    "rounded-full border px-2 py-px text-[11px] font-medium capitalize",
                    TYPE_CLS[m.type]
                  )}
                >
                  {m.type}
                </span>
                <Mono className="text-xs text-muted-foreground">{m.id}</Mono>
                <Pill
                  className={cn(
                    m.status === "proposed" && "border-warning/40 text-warning"
                  )}
                >
                  {m.status}
                </Pill>
                <span className="ml-auto text-xs text-muted-foreground">
                  {m.at}
                </span>
              </div>
              <div className="font-medium">{m.title}</div>
              <p className="text-sm text-muted-foreground">{m.body}</p>
              <div className="flex flex-wrap gap-1.5">
                {m.anchors.map((a) => (
                  <Link
                    key={a}
                    to={`/code?tab=symbols&q=${encodeURIComponent(a.split("::").pop() ?? a)}`}
                    className="flex items-center gap-1 rounded-md border bg-muted/30 px-1.5 py-0.5 font-mono text-[11px] hover:border-primary/40 hover:text-primary"
                  >
                    <AnchorIcon className="size-3" />
                    {a}
                  </Link>
                ))}
              </div>
              <div className="flex items-center gap-2 border-t pt-2 text-xs text-muted-foreground">
                <Avatar
                  name={m.author}
                  agent={m.author.includes("-")}
                  className="size-5 text-[9px]"
                />
                {m.author}
                {m.intent && (
                  <Link
                    to={`/intents/${m.intent}`}
                    className="font-mono text-primary hover:underline"
                  >
                    {m.intent}
                  </Link>
                )}
                <span>· used {m.uses}×</span>
                {m.status === "proposed" && (
                  <span className="ml-auto flex gap-1">
                    <Button
                      size="xs"
                      variant="outline"
                      onClick={() => soon("Accepting memory")}
                    >
                      <CheckIcon /> Accept
                    </Button>
                    <Button
                      size="xs"
                      variant="ghost"
                      onClick={() => soon("Rejecting memory")}
                    >
                      <XIcon />
                    </Button>
                  </span>
                )}
              </div>
            </CardContent>
          </Card>
        ))}
      </div>
    </Page>
  )
}

import { CheckIcon, PlugIcon } from "lucide-react"

import { Page, PageHeader, SectionTitle } from "@/components/app/page"
import { PreviewBadge, PreviewBanner, soon } from "@/components/app/preview"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Card, CardContent } from "@/components/ui/card"
import { INTEGRATIONS, type Integration } from "@/mock/platform"

const CATEGORIES: Integration["category"][] = [
  "Source & agents",
  "Messaging & tracking",
  "Observability",
  "Hosting & data",
  "Compute",
  "Secrets & env",
  "Specs",
]

export function IntegrationsPage() {
  return (
    <Page>
      <PageHeader
        icon={PlugIcon}
        title="Integrations"
        badge={<PreviewBadge />}
        description="Integrations are the core. gittem holds the durable state (repos, intents, memory, indexes, cache) and everything a team already uses plugs in through the same typed events and SDK."
      />
      <PreviewBanner>
        Anything we integrate with, anyone else can integrate the same way via
        the Integration SDK.
      </PreviewBanner>
      {CATEGORIES.map((cat) => (
        <div key={cat} className="flex flex-col gap-3">
          <SectionTitle>{cat}</SectionTitle>
          <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-3 2xl:grid-cols-4">
            {INTEGRATIONS.filter((i) => i.category === cat).map((i) => (
              <Card key={i.name} size="sm">
                <CardContent className="flex flex-col gap-3">
                  <div className="flex items-center gap-3">
                    <div
                      className="flex size-10 shrink-0 items-center justify-center rounded-xl border bg-muted/60 font-mono text-sm font-semibold"
                      style={{
                        color: `color-mix(in oklch, ${i.color} 35%, var(--foreground))`,
                      }}
                    >
                      {i.mono}
                    </div>
                    <div className="min-w-0 flex-1">
                      <div className="font-medium">{i.name}</div>
                      {i.stage1 ? (
                        <Badge
                          variant="outline"
                          className="mt-0.5 h-4 px-1.5 text-[10px] text-muted-foreground"
                        >
                          stage 1
                        </Badge>
                      ) : (
                        <span className="text-[11px] text-muted-foreground">
                          planned
                        </span>
                      )}
                    </div>
                  </div>
                  <p className="min-h-10 text-xs text-muted-foreground">
                    {i.blurb}
                  </p>
                  {i.connected ? (
                    <Button
                      size="sm"
                      variant="secondary"
                      onClick={() => soon(`${i.name} settings`, 1)}
                    >
                      <CheckIcon className="text-success" /> Connected
                    </Button>
                  ) : (
                    <Button
                      size="sm"
                      variant="outline"
                      onClick={() =>
                        soon(`${i.name} integration`, i.stage1 ? 1 : 2)
                      }
                    >
                      Connect
                    </Button>
                  )}
                </CardContent>
              </Card>
            ))}
          </div>
        </div>
      ))}
    </Page>
  )
}

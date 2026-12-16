import { Link } from "react-router"
import {
  DatabaseIcon,
  ExternalLinkIcon,
  PlusIcon,
  RocketIcon,
  Undo2Icon,
} from "lucide-react"

import { Pill } from "@/components/app/mock-ui"
import { Mono, Page, PageHeader, SectionTitle } from "@/components/app/page"
import {
  PreviewBadge,
  PreviewBanner,
  soon,
  SoonButton,
} from "@/components/app/preview"
import { StatusDot } from "@/components/app/status"
import { Card, CardContent } from "@/components/ui/card"
import { cn } from "@/lib/utils"
import { DEPLOYS, ENVIRONMENTS } from "@/mock/ship"

export function EnvironmentsPage() {
  return (
    <Page>
      <PageHeader
        icon={RocketIcon}
        title="Environments & Deploys"
        badge={<PreviewBadge />}
        description="Every intent and variant gets an ephemeral environment: a Neon database branch with masked prod data plus compute on Vercel, Cloudflare, Fly or your own nodes. Branches follow deploys and roll back on their own."
        actions={
          <SoonButton feature="Ephemeral environments" variant="default">
            <PlusIcon /> New environment
          </SoonButton>
        }
      />
      <PreviewBanner>
        Built from the same env.yaml that runs your local and CI jobs.
      </PreviewBanner>

      <SectionTitle>Ephemeral environments</SectionTitle>
      <div className="grid gap-3 md:grid-cols-2 xl:grid-cols-3">
        {ENVIRONMENTS.map((e) => (
          <Card key={e.name} size="sm">
            <CardContent className="flex flex-col gap-2.5">
              <div className="flex items-center gap-2">
                <StatusDot
                  tone={
                    e.status === "live"
                      ? "success"
                      : e.status === "sleeping"
                        ? "muted"
                        : "warning"
                  }
                  pulse={e.status === "live"}
                />
                <Mono className="font-medium">{e.name}</Mono>
                {e.variant && <Pill>variant {e.variant}</Pill>}
                <span className="ml-auto text-xs text-muted-foreground">
                  {e.status}
                </span>
              </div>
              <div className="flex items-center gap-1.5 text-xs text-muted-foreground">
                <DatabaseIcon className="size-3.5 text-chart-2" />
                <Mono>{e.db}</Mono>
              </div>
              <div className="flex items-center gap-1.5 text-xs text-muted-foreground">
                <RocketIcon className="size-3.5 text-primary" /> {e.compute}
              </div>
              <div className="flex items-center justify-between border-t pt-2 text-xs">
                {e.url !== "—" ? (
                  <button
                    onClick={() => soon("Preview URLs")}
                    className="flex items-center gap-1 font-mono text-primary hover:underline"
                  >
                    {e.url} <ExternalLinkIcon className="size-3" />
                  </button>
                ) : (
                  <span className="text-muted-foreground">no URL yet</span>
                )}
                <Link
                  to={`/intents/${e.intent}`}
                  className="font-mono text-muted-foreground hover:text-primary"
                >
                  {e.intent}
                </Link>
              </div>
              <div className="text-[11px] text-muted-foreground">{e.ttl}</div>
            </CardContent>
          </Card>
        ))}
      </div>

      <SectionTitle>Deploy timeline</SectionTitle>
      <Card>
        <CardContent className="flex flex-col">
          {DEPLOYS.map((d, i) => {
            const rb = d.status === "rolled back"
            return (
              <div key={i} className="relative flex gap-4 pb-5 last:pb-0">
                {i < DEPLOYS.length - 1 && (
                  <div className="absolute top-6 left-[11px] h-full w-px bg-border" />
                )}
                <div
                  className={cn(
                    "z-10 flex size-6 shrink-0 items-center justify-center rounded-full border bg-card",
                    rb &&
                      "border-destructive/50 bg-destructive/15 text-destructive",
                    d.status === "progressing" &&
                      "border-primary/50 text-primary"
                  )}
                >
                  {rb ? (
                    <Undo2Icon className="size-3.5" />
                  ) : (
                    <RocketIcon className="size-3" />
                  )}
                </div>
                <div
                  className={cn(
                    "min-w-0 flex-1 rounded-lg",
                    rb &&
                      "border border-destructive/30 bg-destructive/[0.06] p-3"
                  )}
                >
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="font-medium">{d.what}</span>
                    <Pill>{d.env}</Pill>
                    <Pill
                      className={cn(
                        rb && "border-destructive/40 text-destructive",
                        d.status === "verified" && "text-success",
                        d.status === "progressing" && "text-primary"
                      )}
                    >
                      {d.status}
                    </Pill>
                    <span className="ml-auto font-mono text-xs text-muted-foreground">
                      {d.at}
                    </span>
                  </div>
                  <div
                    className={cn(
                      "mt-1 text-sm text-muted-foreground",
                      rb && "text-foreground/90"
                    )}
                  >
                    {d.detail}
                  </div>
                </div>
              </div>
            )
          })}
        </CardContent>
      </Card>
    </Page>
  )
}

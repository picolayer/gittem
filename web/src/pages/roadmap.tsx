import { Link } from "react-router"

import { Page, PageHeader, SectionTitle } from "@/components/app/page"
import { Label } from "@/components/ui/label"
import { Switch } from "@/components/ui/switch"
import { usePrefs } from "@/lib/prefs"
import { ROADMAP } from "@/nav"

/**
 * Every planned area, each with a preview page of sample data. The sidebar only lists working
 * pages; this is where the rest lives, so the product's direction stays one click away.
 */
export function RoadmapPage() {
  const showPreviews = usePrefs((p) => p.showPreviews)
  const setShowPreviews = usePrefs((p) => p.setShowPreviews)
  return (
    <Page>
      <PageHeader
        title="Roadmap"
        actions={
          <Label className="flex cursor-pointer items-center gap-2 rounded-md border px-2.5 py-1.5 text-xs font-normal">
            <Switch
              size="sm"
              checked={showPreviews}
              onCheckedChange={(v) => setShowPreviews(v)}
            />
            Show previews in the sidebar
          </Label>
        }
      />
      <p className="-mt-3 max-w-3xl text-sm text-muted-foreground">
        Planned areas. Each page is a preview with sample data, not your
        project, so it shows what's coming without implying it works today.
      </p>
      {ROADMAP.map((g) => (
        <section key={g.label} className="flex flex-col gap-3">
          <SectionTitle>{g.label}</SectionTitle>
          <div className="grid gap-3 sm:grid-cols-2 xl:grid-cols-3">
            {g.items.map((item) => (
              <Link
                key={item.to}
                to={item.to}
                className="group flex items-start gap-3 rounded-xl border bg-card p-4 outline-hidden transition-colors hover:bg-muted/50 focus-visible:ring-2 focus-visible:ring-ring"
              >
                <item.icon className="mt-0.5 size-4 shrink-0 text-muted-foreground group-hover:text-foreground" />
                <div className="min-w-0">
                  <div className="text-sm font-medium">{item.title}</div>
                  {item.keywords && (
                    <div className="mt-0.5 line-clamp-2 text-xs text-muted-foreground">
                      {item.keywords.slice(0, 6).join(" · ")}
                    </div>
                  )}
                </div>
              </Link>
            ))}
          </div>
        </section>
      ))}
    </Page>
  )
}

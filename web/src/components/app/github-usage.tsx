import { api } from "@/api/client"
import type { GithubAccount } from "@/api/types"
import { useApi } from "@/api/use-api"
import { GithubApps } from "@/components/app/github-apps"
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card"
import { Progress } from "@/components/ui/progress"
import { num } from "@/lib/format"
import { useNow } from "@/lib/use-now"

const LIMIT_NAMES: Record<string, string> = { core: "REST", graphql: "GraphQL" }

function minutes(until: number, now: number): string {
  return `${Math.max(1, Math.ceil((until - now) / 60_000))} min`
}

function Account({ a, now }: { a: GithubAccount; now: number }) {
  const waiting = a.waiting_until !== null && a.waiting_until > now
  return (
    <div className="flex flex-col gap-3 rounded-lg border bg-muted/30 p-3">
      <div className="font-medium first-letter:uppercase">{a.label}</div>
      {waiting && (
        <p role="status" className="text-xs text-destructive">
          GitHub refused more{" "}
          {a.waiting_for && a.waiting_for !== "*"
            ? `${LIMIT_NAMES[a.waiting_for] ?? a.waiting_for} `
            : ""}
          requests. gittem asks again in {minutes(a.waiting_until ?? now, now)};
          until then pages show what was read before.
        </p>
      )}
      {Object.entries(a.limits)
        .filter(([, l]) => l.resets_at > now)
        .map(([name, l]) => (
          <div key={name} className="flex flex-col gap-1.5">
            <div className="flex flex-wrap justify-between gap-x-4 text-xs">
              <span>
                {LIMIT_NAMES[name] ?? name}: {num(l.remaining)} of{" "}
                {num(l.limit)} left
              </span>
              <span className="text-muted-foreground">
                starts over in {minutes(l.resets_at, now)}
              </span>
            </div>
            <Progress
              aria-label={`${LIMIT_NAMES[name] ?? name} requests used this hour`}
              value={l.limit ? ((l.limit - l.remaining) / l.limit) * 100 : 0}
            />
          </div>
        ))}
      <p className="text-xs text-muted-foreground">
        Since the hub started: {num(a.requests)} requests, {num(a.unchanged)} of
        them answered “not changed”, which GitHub doesn't count.{" "}
        {num(a.from_cache)} more reads needed no request.
        {a.refused > 0 && ` GitHub refused ${num(a.refused)}.`}
      </p>
      {a.by.length > 0 && (
        <p className="text-xs text-muted-foreground">
          Requests for:{" "}
          {a.by
            .slice(0, 5)
            .map(([what, n]) => `${what} ${num(n)}`)
            .join(", ")}
        </p>
      )}
    </div>
  )
}

/** What the hub uses of GitHub's request limits, on Settings. */
export function GithubUsageCard() {
  const now = useNow(30_000)
  const { data, error, reload } = useApi(() => api.github(), [now])
  return (
    <Card size="sm">
      <CardHeader>
        <CardTitle>GitHub requests</CardTitle>
        <CardDescription>
          GitHub limits how much an account may read in an hour. Your own
          sign-in's limit is shared with <code>gh</code> and your other tools,
          so gittem's reports stop when a fifth of it is left.
        </CardDescription>
      </CardHeader>
      <CardContent className="flex flex-col gap-3 text-sm">
        {error && !data && <p className="text-destructive">{error}</p>}
        {data?.accounts.length === 0 && (
          <p className="text-muted-foreground">
            The hub hasn't asked GitHub for anything since it started.
          </p>
        )}
        {data?.accounts.map((a) => (
          <Account key={a.id} a={a} now={now} />
        ))}
        {data && <GithubApps apps={data.apps} onChange={reload} />}
      </CardContent>
    </Card>
  )
}

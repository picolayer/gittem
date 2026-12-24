import { useState } from "react"
import { Link } from "react-router"
import { Loader2Icon, RefreshCwIcon } from "lucide-react"
import { toast } from "sonner"

import { api } from "@/api/client"
import type { DiagnosticsState, FailureLabel } from "@/api/types"
import { useApi } from "@/api/use-api"
import { Mono } from "@/components/app/page"
import { errorText } from "@/lib/errors"
import { duration, num, timeAgo } from "@/lib/format"
import { cn } from "@/lib/utils"
import { fileHref } from "@/lib/links"
import { ChangelogCheck } from "@/components/app/changelog-check"
import { Ticks } from "@/components/app/ticks"
import { Pressable } from "@/components/ui/pressable"

const LABEL: Record<FailureLabel["label"], [string, string]> = {
  introduced: ["this change's", "text-destructive"],
  base: ["fails on the base too", "text-muted-foreground"],
  flaky: ["flaky", "text-warning"],
  environment: ["this machine", "text-warning"],
  unknown: ["not checked on the base yet", "text-muted-foreground"],
}

function Part({
  title,
  right,
  children,
}: {
  title: string
  right?: React.ReactNode
  children: React.ReactNode
}) {
  return (
    <div className="flex flex-col gap-1">
      <div className="flex items-center gap-2">
        <span className="text-[11px] font-medium text-muted-foreground">
          {title}
        </span>
        {right}
      </div>
      {children}
    </div>
  )
}

/** Type and lint problems the change introduced, from the last check; checks on request. */
function Problems({
  path,
  state,
  onChecked,
}: {
  path: string
  state: DiagnosticsState | undefined
  onChecked: () => void
}) {
  const [busy, setBusy] = useState(false)
  const check = async () => {
    setBusy(true)
    try {
      await api.checkCheckout(path)
      onChecked()
    } catch (e) {
      toast.error(errorText(e))
    } finally {
      setBusy(false)
    }
  }
  const r = state?.report
  const running = busy || state?.running
  const button = (
    <Pressable
      onClick={check}
      disabled={running}
      className="flex items-center gap-1 text-[11px] text-muted-foreground hover:text-foreground disabled:opacity-60"
      title="Run the project's type checkers and linters on this checkout's change"
    >
      {running ? (
        <Loader2Icon className="size-3 animate-spin" />
      ) : (
        <RefreshCwIcon className="size-3" />
      )}
      {running ? "checking" : "check now"}
    </Pressable>
  )
  return (
    <Part title="Type and lint errors the change introduced" right={button}>
      {!r ? (
        <span className="text-muted-foreground">
          {state?.error ?? "Not checked yet."}
        </span>
      ) : r.new.length === 0 ? (
        <span className="text-muted-foreground">
          None
          {r.existing ? ` (${num(r.existing)} were already on the base)` : ""}
          {" · "}
          {r.runs
            .filter((x) => x.status === "ran")
            .map((x) => x.tool)
            .join(", ") || "no checker ran"}{" "}
          · {timeAgo(state.at)}
          {state.stale && " · edited since"}
        </span>
      ) : (
        <ul className="flex flex-col gap-0.5">
          {r.new.slice(0, 12).map((d) => (
            <li
              key={`${d.path}:${d.line}:${d.col}:${d.code}`}
              className="flex min-w-0 items-baseline gap-2"
            >
              <Link
                to={fileHref(d.path, d.line)}
                className={cn(
                  "shrink-0 font-mono text-[11px] hover:underline",
                  d.severity === "error" ? "text-destructive" : "text-warning"
                )}
              >
                {d.path}:{d.line}
              </Link>
              <span className="shrink-0 text-muted-foreground">
                {d.tool}
                {d.code && ` ${d.code}`}
              </span>
              <span className="min-w-0 truncate" title={d.message}>
                {d.message}
              </span>
            </li>
          ))}
          {r.new.length > 12 && (
            <li className="text-muted-foreground">
              and {num(r.new.length - 12)} more
            </li>
          )}
        </ul>
      )}
    </Part>
  )
}

/** Failing tests of the last run on this code, and whether each is the change's. */
function Failures({ path }: { path: string }) {
  const res = useApi(() => api.failures(path), [path])
  const v = res.data
  return (
    <Part title="Failing tests">
      {res.error ? (
        <span className="text-muted-foreground">{res.error}</span>
      ) : !v ? (
        <span className="text-muted-foreground">…</span>
      ) : !v.run || !v.report ? (
        <span className="text-muted-foreground">
          No failing run recorded on this code.
        </span>
      ) : (
        <>
          <span className="text-muted-foreground">
            {num(v.run.failed)} failed, {num(v.run.passed)} passed in{" "}
            <Mono>{v.run.cmd}</Mono> ({v.run.source}, {timeAgo(v.run.at)})
          </span>
          <ul className="flex flex-col gap-0.5">
            {v.report.failures.slice(0, 15).map((f) => {
              const [words, cls] = LABEL[f.label] ?? [f.label, ""]
              return (
                <li key={f.test} className="flex min-w-0 items-baseline gap-2">
                  <span className={cn("w-44 shrink-0", cls)}>{words}</span>
                  <Mono className="min-w-0 truncate">{f.test}</Mono>
                  {f.why && (
                    <span
                      className="min-w-0 truncate text-muted-foreground"
                      title={f.why}
                    >
                      <Ticks text={f.why} />
                    </span>
                  )}
                  {f.url && (
                    <a
                      href={f.url}
                      target="_blank"
                      rel="noreferrer"
                      className="shrink-0 text-muted-foreground underline"
                    >
                      run
                    </a>
                  )}
                </li>
              )
            })}
          </ul>
          {v.report.notes?.map((n) => (
            <span key={n} className="text-muted-foreground">
              {n}
            </span>
          ))}
        </>
      )}
    </Part>
  )
}

/** What the project checkout's change reaches: the code graph is the checkout's own. */
function Reaches() {
  const res = useApi(() => api.changeImpact(), [])
  const deploys = useApi(() => api.changeDeploys(), []).data?.deploys
  const r = res.data
  if (!r)
    return (
      <Part title="What the change reaches">
        <span className="text-muted-foreground">{res.error ?? "…"}</span>
      </Part>
    )
  const files = r.changed.filter((f) => !f.test).length
  const symbols = r.changed.reduce((n, f) => n + f.symbols.length, 0)
  return (
    <Part title="What the change reaches">
      {!r.changed.length ? (
        <span className="text-muted-foreground">
          Nothing changed against the base.
        </span>
      ) : (
        <div className="flex flex-col gap-1.5">
          <span className="text-muted-foreground">
            {files} changed file{files === 1 ? "" : "s"} ({symbols} symbol
            {symbols === 1 ? "" : "s"}) reach {r.impacted_total} other file
            {r.impacted_total === 1 ? "" : "s"};{" "}
            {r.full_suite
              ? `run the full suite: ${r.full_suite}`
              : `${r.tests.length} of ${r.tests_total} test files to run (${Math.round(r.estimate.percent)}% of the suite${r.estimate.seconds != null ? `, about ${duration(r.estimate.seconds * 1000)}` : ""}).`}
          </span>
          {!!r.unfollowed?.length && !r.full_suite && (
            <span className="text-muted-foreground">
              Couldn&apos;t tell what uses{" "}
              {r.unfollowed.slice(0, 3).join(", ").replaceAll("`", "")}
              {r.unfollowed.length > 3 &&
                ` and ${r.unfollowed.length - 3} more`}
              : run the tests that cover it yourself.
            </span>
          )}
          {r.further && !r.full_suite && (
            <span className="text-muted-foreground">
              {r.further.tests} more test file
              {r.further.tests === 1 ? " uses" : "s use"} the change from
              further away: leave them to CI, or select them with{" "}
              <code>gm test --affected --depth {r.further.depth}</code>.
            </span>
          )}
          {!!r.loaded && !r.further && !r.full_suite && (
            <span className="text-muted-foreground">
              {r.loaded} more test file{r.loaded === 1 ? " loads" : "s load"}{" "}
              the changed code, and none was seen to use what changed: the full
              suite tells for sure.
            </span>
          )}
          {r.shortlist.tests.length > 0 && (
            <ul className="flex flex-col gap-0.5">
              {r.shortlist.tests.map((t) => (
                <li key={t.path} className="flex min-w-0 gap-2 text-[12px]">
                  <Link
                    to={fileHref(t.path)}
                    className="shrink-0 font-mono hover:underline"
                  >
                    {t.path}
                  </Link>
                  <span
                    className="min-w-0 truncate font-mono text-[11px] text-muted-foreground"
                    title={r.reasons[t.path]}
                  >
                    {r.reasons[t.path]}
                  </span>
                </li>
              ))}
            </ul>
          )}
          {r.shortlist.commands.map((c) => (
            <code
              key={c}
              className="w-fit rounded bg-muted px-1.5 py-0.5 font-mono text-[11px]"
            >
              {c}
            </code>
          ))}
          {deploys && deploys.length > 0 && (
            <div className="flex flex-col gap-0.5">
              <span className="text-[11px] font-medium text-muted-foreground">
                Ships in
              </span>
              <ul className="flex flex-col gap-0.5">
                {deploys.map((d) => (
                  <li
                    key={d.id}
                    className="flex min-w-0 items-baseline gap-2 text-[12px]"
                    title={d.files.join("\n")}
                  >
                    <span className="shrink-0 font-medium">{d.name}</span>
                    <span className="shrink-0 text-[11px] text-muted-foreground">
                      {[d.kind, ...d.deploy].join(" · ")}
                    </span>
                    <span className="min-w-0 truncate text-[11px] text-muted-foreground">
                      {d.why === "changed"
                        ? "changed"
                        : `uses the change: ${d.files[0] ?? ""}`}
                    </span>
                  </li>
                ))}
              </ul>
            </div>
          )}
        </div>
      )}
    </Part>
  )
}

/** What a checkout's last check, tests, verified run and the base moving say about it. */
export function WorktreeHealth({
  path,
  main,
}: {
  path: string
  /** The project's own checkout: the one the code index is of. */
  main?: boolean
}) {
  const diag = useApi(() => api.diagnostics(), [path])
  const state = diag.data?.find((d) => d.worktree === path)
  const base = useApi(() => api.baseImpact(path), [path])
  const verified = useApi(() => api.verified(path), [path])
  const changelog = useApi(() => api.changelog(path), [path])
  return (
    <div className="flex flex-col gap-3 rounded-lg border bg-background/50 p-3">
      <Part title="The base moved: does it matter?">
        <span className="whitespace-pre-line text-muted-foreground">
          {base.error ?? base.data?.text ?? "…"}
        </span>
      </Part>
      {main && <Reaches />}
      <Problems path={path} state={state} onChecked={diag.reload} />
      <Failures path={path} />
      <Part title="Changelog">
        {changelog.data ? (
          <ChangelogCheck view={changelog.data} />
        ) : (
          <span className="text-muted-foreground">
            {changelog.error ?? "…"}
          </span>
        )}
      </Part>
      <Part title="Verified here">
        <span
          className={cn(
            "whitespace-pre-line",
            verified.data?.valid && verified.data.record.ok
              ? "text-success"
              : "text-muted-foreground"
          )}
        >
          {verified.data
            ? verified.data.text
            : verified.error
              ? verified.error.replace(
                  /: run gm verify --record$/,
                  ". Agents record one with gm verify --record."
                )
              : "…"}
        </span>
      </Part>
    </div>
  )
}

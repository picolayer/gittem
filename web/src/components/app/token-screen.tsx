import { useState } from "react"
import { EyeIcon, EyeOffIcon, KeyRoundIcon } from "lucide-react"

import { useHub } from "@/api/store"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { WordmarkSvg } from "./logo"
import { Pressable } from "@/components/ui/pressable"

export function TokenScreen() {
  const submitToken = useHub((s) => s.submitToken)
  const [token, setToken] = useState("")
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const [shown, setShown] = useState(false)

  return (
    <div data-drag className="flex min-h-svh items-center justify-center p-6">
      <form
        className="gm-panel flex w-full max-w-md flex-col gap-5 bg-background p-8"
        onSubmit={async (e) => {
          e.preventDefault()
          if (!token.trim()) return
          setBusy(true)
          setError(null)
          const ok = await submitToken(token)
          setBusy(false)
          if (!ok) setError("That token was rejected by the hub.")
        }}
      >
        <div className="flex flex-col gap-4">
          <WordmarkSvg className="h-7" />
          <div>
            <h1 className="text-lg font-semibold">
              Connect to your gittem hub
            </h1>
            <p className="text-sm text-muted-foreground">
              Paste the hub token to continue.
            </p>
          </div>
        </div>
        <div className="rounded-lg border bg-muted/40 p-3 text-xs text-muted-foreground">
          The token is in{" "}
          <code className="font-mono text-foreground">~/.gittem/hub.token</code>{" "}
          on the machine that runs the hub (
          <code className="font-mono">$GITTEM_HOME/hub.token</code> when that is
          set). <code className="font-mono">gm hub</code> also prints a link
          with it when it starts:{" "}
          <code className="font-mono break-all text-foreground">
            {window.location.origin}/?token=…
          </code>
        </div>
        <div className="flex flex-col gap-2">
          <div className="relative">
            <KeyRoundIcon className="absolute top-1/2 left-2.5 size-4 -translate-y-1/2 text-muted-foreground" />
            <Input
              autoFocus
              className="px-8 font-mono"
              placeholder="gt_…"
              aria-label="Hub token"
              type={shown ? "text" : "password"}
              autoComplete="off"
              spellCheck={false}
              value={token}
              onChange={(e) => setToken(e.target.value)}
            />
            <Pressable
              aria-label={shown ? "Hide the token" : "Show the token"}
              aria-pressed={shown}
              onClick={() => setShown((x) => !x)}
              className="absolute top-1/2 right-1.5 flex size-6 -translate-y-1/2 items-center justify-center rounded text-muted-foreground hover:text-foreground"
            >
              {shown ? (
                <EyeOffIcon className="size-4" />
              ) : (
                <EyeIcon className="size-4" />
              )}
            </Pressable>
          </div>
          {error && <p className="text-sm text-destructive">{error}</p>}
        </div>
        <Button type="submit" size="lg" disabled={busy || !token.trim()}>
          {busy ? "Checking…" : "Connect"}
        </Button>
      </form>
    </div>
  )
}

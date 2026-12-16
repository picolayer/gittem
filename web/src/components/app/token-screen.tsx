import { useState } from "react"
import { KeyRoundIcon } from "lucide-react"

import { useHub } from "@/api/store"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { WordmarkSvg } from "./logo"

export function TokenScreen() {
  const submitToken = useHub((s) => s.submitToken)
  const [token, setToken] = useState("")
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)

  return (
    <div
      data-drag
      className="gm-grid-bg flex min-h-svh items-center justify-center p-6"
    >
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
          <code className="font-mono">gm hub</code> prints a URL like{" "}
          <code className="font-mono text-foreground">
            http://127.0.0.1:7420/?token=…
          </code>
          . Open it, or paste the token here.
        </div>
        <div className="flex flex-col gap-2">
          <div className="relative">
            <KeyRoundIcon className="absolute top-1/2 left-2.5 size-4 -translate-y-1/2 text-muted-foreground" />
            <Input
              autoFocus
              className="pl-8 font-mono"
              placeholder="gm_…"
              value={token}
              onChange={(e) => setToken(e.target.value)}
            />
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

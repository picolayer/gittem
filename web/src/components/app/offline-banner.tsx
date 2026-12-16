import { WifiOffIcon } from "lucide-react"

import { useHub } from "@/api/store"

export function OfflineBanner() {
  const connection = useHub((s) => s.connection)
  const hasData = useHub((s) => s.hub !== null)
  if (connection !== "down") return null
  return (
    <div className="flex items-center gap-2 border-b border-destructive/20 bg-destructive/10 px-4 py-2 text-sm text-destructive">
      <WifiOffIcon className="size-4" />
      <span className="font-medium">Hub unreachable.</span>
      <span className="text-destructive/80">
        {hasData ? "Showing the last known state. " : ""}Start it with{" "}
        <code className="font-mono">gm hub</code>; this page reconnects on its
        own.
      </span>
    </div>
  )
}

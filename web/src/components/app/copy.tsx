import { useState } from "react"
import { CheckIcon, CopyIcon, EyeIcon, EyeOffIcon } from "lucide-react"

import { Button } from "@/components/ui/button"
import { useCopy } from "@/lib/copy"
import { cn } from "@/lib/utils"

export function CopyBlock({
  text,
  className,
  label,
  secret,
}: {
  text: string
  /** Part of `text` to hide on screen until asked for; it's copied as it is. */
  secret?: string | null
  className?: string
  label?: string
}) {
  const { copied, copy } = useCopy()
  const [shown, setShown] = useState(false)
  return (
    <div className={cn("rounded-lg border bg-muted/40", className)}>
      {label && (
        <div className="border-b px-3 py-1.5 text-[11px] font-medium text-muted-foreground">
          {label}
        </div>
      )}
      {/* The buttons sit beside the text, not over it: a long line scrolls under neither. */}
      <div className="flex items-end">
        <pre className="gm-scroll min-w-0 flex-1 overflow-x-auto px-3 py-2.5 font-mono text-[12.5px] leading-relaxed whitespace-pre">
          {secret && !shown ? text.replaceAll(secret, "••••••••") : text}
        </pre>
        <div className="flex shrink-0 gap-0.5 p-2">
          {secret && (
            <Button
              size="icon-xs"
              variant="ghost"
              onClick={() => setShown(!shown)}
              aria-label={shown ? "Hide the token" : "Show the token"}
              title={shown ? "Hide the token" : "Show the token"}
            >
              {shown ? <EyeOffIcon /> : <EyeIcon />}
            </Button>
          )}
          <Button
            size="icon-xs"
            variant="ghost"
            onClick={() => void copy(text)}
            aria-label="Copy"
          >
            {copied ? <CheckIcon className="text-success" /> : <CopyIcon />}
          </Button>
        </div>
      </div>
    </div>
  )
}

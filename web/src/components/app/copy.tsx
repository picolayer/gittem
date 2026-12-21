import { CheckIcon, CopyIcon } from "lucide-react"

import { Button } from "@/components/ui/button"
import { useCopy } from "@/lib/copy"
import { cn } from "@/lib/utils"

export function CopyBlock({
  text,
  className,
  label,
}: {
  text: string
  className?: string
  label?: string
}) {
  const { copied, copy } = useCopy()
  return (
    <div
      className={cn("group relative rounded-lg border bg-muted/40", className)}
    >
      {label && (
        <div className="border-b px-3 py-1.5 text-[11px] font-medium text-muted-foreground">
          {label}
        </div>
      )}
      <pre className="gm-scroll overflow-x-auto px-3 py-2.5 pr-12 font-mono text-[12.5px] leading-relaxed whitespace-pre">
        {text}
      </pre>
      <Button
        size="icon-xs"
        variant="ghost"
        className="absolute right-2 bottom-2"
        onClick={() => void copy(text)}
        aria-label="Copy"
      >
        {copied ? <CheckIcon className="text-success" /> : <CopyIcon />}
      </Button>
    </div>
  )
}

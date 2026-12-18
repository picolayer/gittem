import { ShieldCheckIcon } from "lucide-react"
import type { AgentId } from "@/api/types"
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "@/components/ui/tooltip"
import { cn } from "@/lib/utils"

const AGENT_NAMES: Record<AgentId, string> = {
  claude: "Claude Code",
  codex: "Codex",
  cursor: "Cursor",
  copilot: "Copilot",
  gemini: "Gemini CLI",
  windsurf: "Windsurf",
  cline: "Cline",
  continue: "Continue",
  junie: "Junie",
  roo: "Roo Code",
  aider: "Aider",
  opencode: "opencode",
}
export const agentName = (id: AgentId) => AGENT_NAMES[id] ?? id

/** A prose rule backed by a machine check in .gittem/checks.yaml. */
export function EnforcedBadge({ ids }: { ids: string[] }) {
  if (ids.length === 0) return null
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <span
            data-enforced={ids.join(" ")}
            className="inline-flex h-5 shrink-0 items-center gap-1 rounded-md border border-success/30 bg-success/10 px-1.5 text-[11px] whitespace-nowrap text-success"
          />
        }
      >
        <ShieldCheckIcon className="size-3" /> enforced
      </TooltipTrigger>
      <TooltipContent>
        Checked on every change by {ids.join(", ")}
      </TooltipContent>
    </Tooltip>
  )
}

export function AgentChip({ id, muted }: { id: AgentId; muted?: boolean }) {
  return (
    <span
      className={cn(
        "inline-flex h-5 items-center rounded-md border px-1.5 text-[11px] whitespace-nowrap",
        muted
          ? "border-dashed text-muted-foreground"
          : "bg-muted/60 text-foreground/90"
      )}
    >
      {agentName(id)}
    </span>
  )
}

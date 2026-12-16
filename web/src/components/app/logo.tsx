import { cn } from "@/lib/utils"

// Wordmark: "gittem" set in Jersey 25 (SIL OFL 1.1, brand/fonts/), converted to outlines
// so nothing has to load a web font. Source: brand/wordmark.svg. Uses currentColor.
const WORD =
  "M210 -210V-180H330V-210H360V-450H210V-420H180V-210ZM180 0V30H210V60H330V30H360V-90H330V-60H150V-90H90V-120H60V-180H30V-450H60V-510H90V-540H150V-570H510V60H480V120H450V150H390V180H150V150H90V120H60V60H30V0ZM780 -750V-630H630V-750ZM780 -540V0H630V-540ZM1080 -150V-120H1170V0H1020V-30H960V-60H930V-120H900V-420H840V-540H900V-600H930V-630H960V-660H990V-690H1020V-720H1050V-540H1170V-420H1050V-150ZM1440 -150V-120H1530V0H1380V-30H1320V-60H1290V-120H1260V-420H1200V-540H1260V-600H1290V-630H1320V-660H1350V-690H1380V-720H1410V-540H1530V-420H1410V-150ZM1770 -150V-120H1890V-150H1920V-180H2070V-120H2040V-60H2010V-30H1950V0H1710V-30H1650V-60H1620V-120H1590V-450H1620V-510H1650V-540H1710V-570H1950V-540H2010V-510H2040V-450H2070V-240H1740V-150ZM1740 -420V-330H1920V-420H1890V-450H1770V-420ZM2340 -450V-420H2310V0H2160V-570H2310V-540H2340V-570H2490V-540H2520V-510H2550V-540H2580V-570H2730V-540H2790V-510H2820V-450H2850V0H2700V-420H2670V-450H2610V-420H2580V0H2430V-420H2400V-450Z"

export function WordmarkSvg({ className }: { className?: string }) {
  return (
    <svg
      viewBox="30 -750 2820 930"
      preserveAspectRatio="xMinYMid meet"
      className={cn("h-5 w-auto self-start", className)}
      role="img"
      aria-label="gittem"
    >
      <path fill="currentColor" d={WORD} />
    </svg>
  )
}

/** The app icon (brand/icon-pixels.txt): a pixel-drawn branch, on a tile. For places that only fit a square. */
const ICON =
  "M1 0h4v1h-4zM11 0h4v1h-4zM0 1h6v1h-6zM10 1h6v1h-6zM0 2h2v1h-2zM4 2h2v1h-2zM10 2h2v1h-2zM14 2h2v1h-2zM0 3h2v1h-2zM4 3h2v1h-2zM10 3h2v1h-2zM14 3h2v1h-2zM0 4h6v1h-6zM10 4h6v1h-6zM1 5h4v1h-4zM11 5h4v1h-4zM2 6h2v1h-2zM12 6h2v1h-2zM2 7h2v1h-2zM11 7h3v1h-3zM2 8h2v1h-2zM6 8h7v1h-7zM2 9h2v1h-2zM5 9h6v1h-6zM2 10h5v1h-5zM2 11h3v1h-3zM1 12h4v1h-4zM0 13h6v1h-6zM0 14h2v1h-2zM4 14h2v1h-2zM0 15h2v1h-2zM4 15h2v1h-2zM0 16h6v1h-6zM1 17h4v1h-4z"

export function LogoMark({ className }: { className?: string }) {
  return (
    <span
      className={cn(
        "inline-flex size-7 shrink-0 items-center justify-center rounded-[22%] bg-foreground text-background",
        className
      )}
    >
      <svg
        viewBox="-4 -3 24 24"
        className="size-full"
        shapeRendering="crispEdges"
        aria-hidden
      >
        <path fill="currentColor" d={ICON} />
      </svg>
    </span>
  )
}

export function Wordmark() {
  return (
    <div className="flex items-center">
      <LogoMark className="hidden group-data-[collapsible=icon]:inline-flex" />
      <div className="flex min-w-0 flex-col gap-1.5 group-data-[collapsible=icon]:hidden">
        <WordmarkSvg className="h-[20px]" />
        <span className="pl-px text-[11px] leading-none text-muted-foreground">
          Agentic Codebase
        </span>
      </div>
    </div>
  )
}

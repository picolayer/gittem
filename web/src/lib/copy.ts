import { useCallback, useEffect, useRef, useState } from "react"
import { toast } from "sonner"

/** The old way, for pages served over plain HTTP from another machine, which have no clipboard API. */
function copyBySelecting(text: string): boolean {
  const before = document.activeElement
  const area = document.createElement("textarea")
  area.value = text
  area.style.cssText = "position:fixed;top:0;opacity:0"
  document.body.append(area)
  area.select()
  try {
    // oxlint-disable-next-line typescript/no-deprecated -- nothing else copies without HTTPS
    return document.execCommand("copy")
  } catch {
    return false
  } finally {
    area.remove()
    if (before instanceof HTMLElement) before.focus()
  }
}

/** Copy text; when the browser refuses, say so and leave the text where it can be selected. */
export async function copyText(text: string): Promise<boolean> {
  // The DOM types say it's always there; over plain HTTP it isn't.
  const clipboard = navigator.clipboard as Clipboard | undefined
  try {
    if (clipboard) {
      await clipboard.writeText(text)
      return true
    }
  } catch {
    // Refused: try the other way.
  }
  if (copyBySelecting(text)) return true
  toast.error("The browser didn't allow copying", {
    description: "Select this and press ⌘C or Ctrl+C: " + text,
    duration: 20_000,
  })
  return false
}

/** `copied` is true for a moment after a copy that worked. */
export function useCopy() {
  const [copied, setCopied] = useState(false)
  const timer = useRef<number>(undefined)
  useEffect(() => () => window.clearTimeout(timer.current), [])
  const copy = useCallback(async (text: string) => {
    if (!(await copyText(text))) return
    setCopied(true)
    window.clearTimeout(timer.current)
    timer.current = window.setTimeout(() => setCopied(false), 1200)
  }, [])
  return { copied, copy }
}

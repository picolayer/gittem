import { toast } from "sonner"

/** What went wrong, in words: an Error's message, else the thrown value as text. */
export function errorText(e: unknown): string {
  return e instanceof Error ? e.message : String(e)
}

/** Tell the user an action failed, and why. */
export function showError(title: string, e: unknown) {
  toast.error(title, { description: errorText(e) })
}

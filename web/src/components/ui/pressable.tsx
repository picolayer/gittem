import type { ComponentProps } from "react"

import { cn } from "@/lib/utils"

/**
 * Something you press that isn't shaped like a button: a row, a tab, a chip, a word in a line.
 * It brings the behaviour (never submits a form, a focus ring, a disabled state) and no look of
 * its own. For anything that reads as a button, use `Button`.
 */
export function Pressable({ className, ...props }: ComponentProps<"button">) {
  return (
    <button
      type="button"
      data-slot="pressable"
      className={cn(
        "outline-hidden focus-visible:ring-2 focus-visible:ring-ring disabled:pointer-events-none disabled:opacity-50",
        className
      )}
      {...props}
    />
  )
}

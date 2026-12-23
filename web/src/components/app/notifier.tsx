import { useInboxSync } from "@/api/use-inbox"

/** Keeps the inbox loaded for the sidebar and its page. */
export function Notifier() {
  useInboxSync()
  return null
}

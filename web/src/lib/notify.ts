import type { InboxItem } from "@/api/types"

/** The newest news this browser was told about, by the hub's clock. */
const TOLD = "gittem.notified"
/** One tab per browser notifies, whatever number of them are open. */
const LOCK = "gittem.notify"
/** More than this many at once become one notification. */
const AT_ONCE = 3

/**
 * What a notification says. Others can read a screen or a lock screen, so it names the kind of
 * thing and the project, never a secret, a command or a path.
 */
const SAYS: Partial<Record<InboxItem["kind"], string>> = {
  secret_approval: "An agent is waiting for your approval",
  service_died: "A local service stopped working",
  credential: "A credential was pushed and needs revoking",
  disk: "A machine is almost out of disk space",
}

export const canNotify = () => "Notification" in window && "locks" in navigator

/** Asks the browser, when it hasn't been asked. True when notifications may be shown. */
export async function askToNotify(): Promise<boolean> {
  if (!canNotify()) return false
  localStorage.removeItem(TOLD)
  return (await Notification.requestPermission()) === "granted"
}

/** Items to tell the person about: urgent, open and unread, with news since the last ones. */
export function toTell(items: InboxItem[], told: number): InboxItem[] {
  return items.filter(
    (i) =>
      i.priority === "urgent" &&
      i.state === "open" &&
      !i.read &&
      i.changed_at > told
  )
}

let holds = false
const holders = new Set<() => void>()

/** Whether this is the tab that notifies: it stays connected to the hub while it is hidden. */
export const notifies = () => holds

/** Calls back when this tab becomes the one that notifies. */
export function onNotifies(f: () => void) {
  holders.add(f)
}

/** Take turns with the other tabs: `mine` is called once it is this one. Returns how to stop. */
export function takeTurn(mine: () => void): () => void {
  const abort = new AbortController()
  let release = () => {}
  navigator.locks
    .request(LOCK, { signal: abort.signal }, () => {
      holds = true
      mine()
      for (const f of holders) f()
      return new Promise<void>((resolve) => {
        release = resolve
      })
    })
    .catch(() => undefined)
  return () => {
    holds = false
    abort.abort()
    release()
  }
}

/** Shows what is new since the last time, unless the person is looking at gittem already. */
export function notify(
  items: InboxItem[],
  projectName: (id: string) => string,
  open: () => void
) {
  if (!holds || Notification.permission !== "granted") return
  const newest = Math.max(0, ...items.map((i) => i.changed_at))
  const before = localStorage.getItem(TOLD)
  localStorage.setItem(TOLD, String(Math.max(newest, Number(before))))
  // Just turned on: what is in the inbox already isn't news.
  if (before === null || document.hasFocus()) return
  const news = toTell(items, Number(before))
  const show = (title: string, tag: string, body?: string) => {
    const n = new Notification(title, { body, tag, icon: "/favicon-32.png" })
    n.onclick = () => {
      window.focus()
      open()
      n.close()
    }
  }
  if (news.length > AT_ONCE) {
    show(`${news.length} things need you now`, "gittem")
    return
  }
  for (const i of news)
    show(
      SAYS[i.kind] ?? "Something needs you now",
      i.id,
      i.project ? projectName(i.project) : undefined
    )
}

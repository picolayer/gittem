import { useEffect } from "react"
import { create } from "zustand"

import { showError } from "@/lib/errors"
import { api } from "./client"
import { useHub } from "./store"
import type { InboxAction, InboxItem } from "./types"

interface InboxStore {
  /** Items of every state, most urgent first. None until the hub answered. */
  items: InboxItem[] | null
  failed: boolean
  load: () => Promise<void>
  act: (ids: string[], action: InboxAction, until?: number) => Promise<void>
}

export const isUnread = (i: InboxItem) => i.state === "open" && !i.read

/** Counts requests and changes: an answer from before a newer one is dropped. */
let turn = 0

/** What an item looks like after an action, shown before the hub answers. */
function after(
  i: InboxItem,
  action: InboxAction,
  until: number | null
): InboxItem {
  if (action === "read") return { ...i, read: true }
  if (action === "done")
    return { ...i, read: true, done_at: Date.now(), state: "done" }
  if (action === "snooze")
    return {
      ...i,
      read: true,
      done_at: null,
      snoozed_until: until,
      state: "snoozed",
    }
  return {
    ...i,
    done_at: null,
    snoozed_until: null,
    state: i.closed_at ? "done" : "open",
  }
}

/** One copy for the sidebar, the Inbox page and notifications. */
export const useInbox = create<InboxStore>((set, get) => ({
  items: null,
  failed: false,
  load: async () => {
    const mine = ++turn
    try {
      const { items } = await api.inbox()
      if (mine === turn) set({ items, failed: false })
    } catch {
      if (mine === turn) set({ failed: true })
    }
  },
  act: async (ids, action, until) => {
    const mine = ++turn
    const chosen = new Set(ids)
    set({
      items:
        get().items?.map((i) =>
          chosen.has(i.id) ? after(i, action, until ?? null) : i
        ) ?? null,
    })
    try {
      await api.inboxAct(ids, action, until)
    } catch (e) {
      showError("Couldn't change the inbox", e)
    }
    // An event may have asked for it already.
    if (mine === turn) await get().load()
  },
}))

/** Keeps the inbox current: the hub says when it changes. Used once, by the shell. */
export function useInboxSync() {
  const version = useHub((s) => s.inboxVersion)
  const reconnects = useHub((s) => s.reconnectVersion)
  const signedIn = useHub((s) => s.auth === "ok")
  const load = useInbox((s) => s.load)
  useEffect(() => {
    if (signedIn) void load()
  }, [signedIn, version, reconnects, load])
}

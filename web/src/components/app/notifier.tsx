import { useEffect, useState } from "react"
import { useNavigate } from "react-router"

import { useHub } from "@/api/store"
import { useInbox, useInboxSync } from "@/api/use-inbox"
import { canNotify, notify, takeTurn } from "@/lib/notify"
import { usePrefs } from "@/lib/prefs"

/** Keeps the inbox loaded, and shows its urgent news as notifications once turned on. */
export function Notifier() {
  useInboxSync()
  const on = usePrefs((p) => p.notify) && canNotify()
  const items = useInbox((s) => s.items)
  const navigate = useNavigate()
  // The first look comes after the turn: it sets what counts as news from then on.
  const [turn, setTurn] = useState(0)
  useEffect(
    () => (on ? takeTurn(() => setTurn((n) => n + 1)) : undefined),
    [on]
  )
  useEffect(() => {
    if (!on || !turn || !items) return
    const { projects } = useHub.getState()
    notify(
      items,
      (id) => projects[id]?.name ?? id,
      () => void navigate("/inbox")
    )
  }, [on, turn, items, navigate])
  return null
}

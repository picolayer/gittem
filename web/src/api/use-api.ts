import { useCallback, useEffect, useEffectEvent, useState } from "react"

import { errorText } from "@/lib/errors"
import { withSignal } from "./client"
import { currentProjectId, projectState, useHub } from "./store"

interface Slot<T> {
  key: string | null
  /** The project the data is of: another project's is never shown. */
  project: string | null
  data: T | null
  error: string | null
}

/**
 * Tiny data hook for on-demand API reads. Re-runs when `deps` or the current project change,
 * and when the event stream reconnects, for what changed meanwhile.
 * Keeps the previous data while a new request is in flight, or when it fails, but only within
 * one project: after a switch, `data` is null until the new project answers.
 *
 * Nothing is asked for before the hub said which projects it has. `needsProject` is for a part
 * about the project on a page that is there without one: it stays empty then.
 */
export function useApi<T>(
  fn: () => Promise<T>,
  deps: unknown[],
  { needsProject = false }: { needsProject?: boolean } = {}
) {
  const [nonce, setNonce] = useState(0)
  const project = useHub(currentProjectId)
  const reconnect = useHub((s) => s.reconnectVersion)
  const state = useHub(projectState)
  const ask = state === "ok" || (state !== "loading" && !needsProject)
  const key = `${JSON.stringify([project, reconnect, ...deps])}#${nonce}`
  const [slot, setSlot] = useState<Slot<T>>({
    key: null,
    project: null,
    data: null,
    error: null,
  })

  // The latest `fn`, without re-running the request when only its closure changed.
  const load = useEffectEvent(fn)
  const settle = useEffectEvent((data: T | null, error: string | null) =>
    setSlot((s) => ({
      key,
      project,
      data: error === null || s.project !== project ? data : s.data,
      error,
    }))
  )

  useEffect(() => {
    if (!ask) return
    let alive = true
    // Leaving the page or asking for something else frees the connection to the hub.
    const abort = new AbortController()
    withSignal(abort.signal, load).then(
      (data) => {
        if (alive) settle(data, null)
      },
      (e: unknown) => {
        if (alive) settle(null, errorText(e))
      }
    )
    return () => {
      alive = false
      abort.abort()
    }
  }, [key, ask])

  const reload = useCallback(() => setNonce((n) => n + 1), [])
  const current = slot.key === key
  return {
    data: slot.project === project ? slot.data : null,
    error: current ? slot.error : null,
    loading: !current && (ask || state === "loading"),
    reload,
  }
}

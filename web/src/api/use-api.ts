import { useCallback, useEffect, useEffectEvent, useState } from "react"
import { errorText } from "@/lib/errors"

interface Slot<T> {
  key: string | null
  data: T | null
  error: string | null
}

/**
 * Tiny data hook for on-demand API reads. Re-runs when `deps` change.
 * Keeps the previous data while a new request is in flight.
 */
export function useApi<T>(fn: () => Promise<T>, deps: unknown[]) {
  const [nonce, setNonce] = useState(0)
  const key = `${JSON.stringify(deps)}#${nonce}`
  const [slot, setSlot] = useState<Slot<T>>({
    key: null,
    data: null,
    error: null,
  })

  // The latest `fn`, without re-running the request when only its closure changed.
  const load = useEffectEvent(fn)

  useEffect(() => {
    let alive = true
    load().then(
      (data) => {
        if (alive) setSlot({ key, data, error: null })
      },
      (e: unknown) => {
        if (alive)
          setSlot((s) => ({
            key,
            data: s.data,
            error: errorText(e),
          }))
      }
    )
    return () => {
      alive = false
    }
  }, [key])

  const reload = useCallback(() => setNonce((n) => n + 1), [])
  const current = slot.key === key
  return {
    data: slot.data,
    error: current ? slot.error : null,
    loading: !current,
    reload,
  }
}

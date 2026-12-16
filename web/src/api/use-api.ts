import { useCallback, useEffect, useState } from "react"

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

  useEffect(() => {
    let alive = true
    fn().then(
      (data) => {
        if (alive) setSlot({ key, data, error: null })
      },
      (e: unknown) => {
        if (alive)
          setSlot((s) => ({
            key,
            data: s.data,
            error: e instanceof Error ? e.message : String(e),
          }))
      }
    )
    return () => {
      alive = false
    }
    // `key` captures deps; `fn` is a fresh closure each render by design.
    // eslint-disable-next-line react-hooks/exhaustive-deps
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

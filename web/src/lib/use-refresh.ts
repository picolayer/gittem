import { useEffect, useState } from "react"

/**
 * A count that goes up every `interval` ms while the page is on screen, and at once when it's
 * shown again after longer than that: for `useApi` deps of data the hub sends no event for.
 */
export function useRefresh(interval = 60_000) {
  const [n, setN] = useState(0)
  useEffect(() => {
    let last = Date.now()
    const check = () => {
      if (document.hidden || Date.now() - last < interval) return
      last = Date.now()
      setN((x) => x + 1)
    }
    const t = window.setInterval(check, Math.min(interval, 5000))
    document.addEventListener("visibilitychange", check)
    return () => {
      window.clearInterval(t)
      document.removeEventListener("visibilitychange", check)
    }
  }, [interval])
  return n
}

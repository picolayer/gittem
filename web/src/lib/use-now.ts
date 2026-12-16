import { useEffect, useState } from "react"

/** Re-renders every `interval` ms so relative times stay fresh. */
export function useNow(interval = 5000) {
  const [now, setNow] = useState(() => Date.now())
  useEffect(() => {
    const t = window.setInterval(() => setNow(Date.now()), interval)
    return () => window.clearInterval(t)
  }, [interval])
  return now
}

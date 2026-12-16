import { useLayoutEffect, useState, type RefObject } from "react"

/**
 * Windowed rendering for a scroll container of fixed-height rows: only the rows in view (plus
 * `overscan`) are rendered, so a 90k-line file costs the same as a 50-line one.
 */
export function useVirtual(
  scroller: RefObject<HTMLElement | null>,
  count: number,
  rowHeight: number,
  overscan = 30
) {
  const [win, setWin] = useState({ top: 0, height: 800 })
  useLayoutEffect(() => {
    const el = scroller.current
    if (!el) return
    let raf = 0
    const read = () => {
      raf = 0
      setWin((w) =>
        w.top === el.scrollTop && w.height === el.clientHeight
          ? w
          : { top: el.scrollTop, height: el.clientHeight }
      )
    }
    const onScroll = () => {
      if (!raf) raf = requestAnimationFrame(read)
    }
    read()
    el.addEventListener("scroll", onScroll, { passive: true })
    const ro = new ResizeObserver(onScroll)
    ro.observe(el)
    return () => {
      el.removeEventListener("scroll", onScroll)
      ro.disconnect()
      cancelAnimationFrame(raf)
    }
  }, [scroller])
  const start = Math.max(0, Math.floor(win.top / rowHeight) - overscan)
  const end = Math.min(
    count,
    Math.ceil((win.top + win.height) / rowHeight) + overscan
  )
  return { start, end, total: count * rowHeight, offset: start * rowHeight }
}

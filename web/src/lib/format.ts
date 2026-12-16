export function timeAgo(
  ms: number | null | undefined,
  now = Date.now()
): string {
  if (!ms) return "—"
  const s = Math.max(0, Math.round((now - ms) / 1000))
  if (s < 5) return "just now"
  if (s < 60) return `${s}s ago`
  const m = Math.round(s / 60)
  if (m < 60) return `${m}m ago`
  const h = Math.round(m / 60)
  if (h < 48) return `${h}h ago`
  return `${Math.round(h / 24)}d ago`
}

export function duration(ms: number | null | undefined): string {
  if (ms == null || ms < 0) return "—"
  if (ms < 1000) return `${Math.round(ms)}ms`
  const s = ms / 1000
  if (s < 60) return `${s.toFixed(s < 10 ? 1 : 0)}s`
  const m = Math.floor(s / 60)
  const rs = Math.round(s % 60)
  if (m < 60) return `${m}m ${rs}s`
  return `${Math.floor(m / 60)}h ${m % 60}m`
}

export function mem(mb: number): string {
  if (mb >= 1024) return `${(mb / 1024).toFixed(mb >= 10240 ? 0 : 1)} GB`
  return `${Math.round(mb)} MB`
}

/** Disk sizes in MB, shown as MB / GB / TB. */
export function disk(mb: number): string {
  if (mb >= 1024 * 1024)
    return `${(mb / (1024 * 1024)).toFixed(mb >= 10 * 1024 * 1024 ? 0 : 1)} TB`
  return mem(mb)
}

export function num(n: number): string {
  return new Intl.NumberFormat("en-US").format(n)
}

export function clockTime(ms: number): string {
  return new Date(ms).toLocaleTimeString([], { hour12: false })
}

export function basename(path: string): string {
  const i = path.lastIndexOf("/")
  return i === -1 ? path : path.slice(i + 1)
}

export function dirname(path: string): string {
  const i = path.lastIndexOf("/")
  return i === -1 ? "" : path.slice(0, i)
}

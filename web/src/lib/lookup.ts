import { num } from "./format"

/** How far the package lookup got: from `/api/deps` (its summary) or `/api/attention`. */
export interface Lookup {
  /** none | running | done | partial | offline */
  status?: string
  /** Packages in the lockfiles, and how many of them are public: the ones looked up. */
  total?: number
  public?: number
  /** Public packages without an answer. */
  unchecked?: number
}

/**
 * A count that comes from looking packages up, as it can be shown: null when nothing was looked
 * up, since "0" would then say all is well. `why` says what is missing, or is null when every
 * package was looked up.
 */
export function lookedUp(
  count: number,
  l: Lookup
): { value: string | null; why: string | null } {
  if (l.total === 0) return { value: null, why: "no packages found" }
  if (l.public === 0)
    return { value: null, why: "private packages aren't looked up" }
  const unchecked = l.unchecked ?? 0
  if (!unchecked) return { value: num(count), why: null }
  if (l.public !== undefined && unchecked < l.public)
    return {
      value: num(count),
      why: `${num(unchecked)} of ${num(l.public)} not looked up`,
    }
  const why =
    l.status === "offline"
      ? "not looked up: offline"
      : l.status === "running"
        ? "looking up…"
        : l.status === "partial"
          ? "not looked up: lookup failed"
          : "not looked up yet"
  return { value: null, why }
}

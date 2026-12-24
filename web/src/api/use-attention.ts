import { useEffect } from "react"
import { create } from "zustand"

import { errorText } from "@/lib/errors"
import { api } from "./client"
import { currentProjectId, projectState, useHub } from "./store"
import type { Attention } from "./types"

interface AttentionState {
  data: Attention | null
  project: string | null
  /** The project of the newest request; older answers are dropped. */
  wanted: string | null | undefined
  inflight: boolean
  /** Why the newest request failed, until one succeeds. */
  error: string | null
  load: (project: string | null) => void
}

/** How many times parts still being computed are asked for every 4 s, before once a minute. */
const FAST_POLLS = 15

/** One shared copy of `/api/attention`, so the sidebar and Home don't each fetch it. */
const useAttentionStore = create<AttentionState>((set, get) => ({
  data: null,
  project: null,
  wanted: undefined,
  inflight: false,
  error: null,
  load: (project) => {
    // One request at a time per project; switching project starts a new one at once.
    if (get().inflight && get().wanted === project) return
    set({
      inflight: true,
      wanted: project,
      error: get().wanted === project ? get().error : null,
    })
    api.attention(project).then(
      (data) => {
        if (get().wanted === project)
          set({ data, project, inflight: false, error: null })
      },
      (e: unknown) => {
        if (get().wanted === project)
          set({ inflight: false, error: errorText(e) })
      }
    )
  },
}))

/**
 * Counts of what needs attention in the current project. Reloads when the project changes,
 * when conflicts, watches or dependencies change on the hub, and once a minute (pull requests
 * and CI come from GitHub, which the hub polls). Parts still computing are reloaded sooner.
 */
export function useAttention(): Attention | null {
  const project = useHub(currentProjectId)
  const conflictsVersion = useHub((s) => s.conflictsVersion)
  const watchVersion = useHub((s) => s.watchVersion)
  const depsVersion = useHub((s) => s.depsVersion)
  const teamVersion = useHub((s) => s.teamVersion)
  const reconnectVersion = useHub((s) => s.reconnectVersion)
  const { data, project: loadedFor, load } = useAttentionStore()
  const ask = useHub((s) => projectState(s) === "ok")

  useEffect(() => {
    if (ask) load(project)
  }, [
    ask,
    project,
    conflictsVersion,
    watchVersion,
    depsVersion,
    teamVersion,
    reconnectVersion,
    load,
  ])

  const pending = !data || loadedFor !== project || !!data.pending?.length
  useEffect(() => {
    if (!ask) return
    // A part that stays pending (a repository with no commits, say) isn't asked for forever.
    let soon = pending ? FAST_POLLS : 0
    let t: number
    const next = () => {
      t = window.setTimeout(
        () => {
          load(project)
          next()
        },
        soon-- > 0 ? 4000 : 60000
      )
    }
    next()
    return () => window.clearTimeout(t)
  }, [ask, project, pending, load])

  return ask && loadedFor === project ? data : null
}

/** Why the counts couldn't be loaded, and a way to ask again. */
export function useAttentionError() {
  const project = useHub(currentProjectId)
  const { error, load } = useAttentionStore()
  return { error, retry: () => load(project) }
}

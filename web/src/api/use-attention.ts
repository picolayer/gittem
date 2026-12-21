import { useEffect } from "react"
import { create } from "zustand"

import { api } from "./client"
import { currentProjectId, useHub } from "./store"
import type { Attention } from "./types"

interface AttentionState {
  data: Attention | null
  project: string | null
  /** The project of the newest request; older answers are dropped. */
  wanted: string | null | undefined
  inflight: boolean
  load: (project: string | null) => void
}

/** One shared copy of `/api/attention`, so the sidebar and Home don't each fetch it. */
const useAttentionStore = create<AttentionState>((set, get) => ({
  data: null,
  project: null,
  wanted: undefined,
  inflight: false,
  load: (project) => {
    // One request at a time per project; switching project starts a new one at once.
    if (get().inflight && get().wanted === project) return
    set({ inflight: true, wanted: project })
    api.attention(project).then(
      (data) => {
        if (get().wanted === project) set({ data, project, inflight: false })
      },
      () => {
        if (get().wanted === project) set({ inflight: false })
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

  useEffect(() => {
    load(project)
  }, [
    project,
    conflictsVersion,
    watchVersion,
    depsVersion,
    teamVersion,
    reconnectVersion,
    load,
  ])

  const pending =
    !data ||
    loadedFor !== project ||
    data.conflicts === null ||
    data.pulls === null ||
    data.dead_code === null ||
    data.comments === null ||
    data.deps === null
  useEffect(() => {
    const t = window.setInterval(() => load(project), pending ? 4000 : 60000)
    return () => window.clearInterval(t)
  }, [project, pending, load])

  return loadedFor === project ? data : null
}

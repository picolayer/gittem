import { lazy, type ReactNode } from "react"

import { projectState, useHub } from "@/api/store"
import { needsProject } from "@/nav"

const AddFirstProject = lazy(() =>
  import("./no-project").then((m) => ({ default: m.AddFirstProject }))
)
const ProjectInError = lazy(() =>
  import("./no-project").then((m) => ({ default: m.ProjectInError }))
)

/**
 * In place of a project's pages when there is no project to show: how to add one, or what is
 * wrong with the current one. Each page would say so in its own way, or show zeros.
 */
export function ProjectGate({
  pathname,
  children,
}: {
  pathname: string
  children: ReactNode
}) {
  const state = useHub(projectState)
  if (needsProject(pathname)) {
    if (state === "none") return <AddFirstProject />
    if (state === "error") return <ProjectInError />
  }
  return children
}

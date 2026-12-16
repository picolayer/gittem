import { SkullIcon } from "lucide-react"
import { Page, PageHeader, RelatedLink } from "@/components/app/page"
import { currentProjectId, useHub } from "@/api/store"
import { DeadTab } from "./code/dead-tab"

export function DeadCodePage() {
  const projectId = useHub(currentProjectId)
  return (
    <Page className="min-h-0 max-w-none flex-1">
      <PageHeader
        icon={SkullIcon}
        title="Dead code"
        actions={
          <RelatedLink to="/comments?tab=commented">
            Commented-out code
          </RelatedLink>
        }
      />
      <DeadTab key={projectId ?? ""} active />
    </Page>
  )
}

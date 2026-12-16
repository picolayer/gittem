import { Link } from "react-router"
import { CompassIcon } from "lucide-react"

import { EmptyState, Page } from "@/components/app/page"
import { Button } from "@/components/ui/button"

export function NotFoundPage() {
  return (
    <Page>
      <EmptyState icon={CompassIcon} title="Nothing here">
        <p className="mb-4">This page doesn't exist in the demo.</p>
        <Button render={<Link to="/" />}>Back to overview</Button>
      </EmptyState>
    </Page>
  )
}

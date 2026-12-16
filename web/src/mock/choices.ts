/** Sample data for choosing between visual variants of an intent. */

export type VariantKey = "A" | "B" | "C"

export const CHOICE_ROUTES = ["/orders/:id", "/orders/:id/refund"] as const
export type ChoiceRoute = (typeof CHOICE_ROUTES)[number]

export const CHOICE_VARIANTS: {
  key: VariantKey
  title: string
  note: string
  preview: string
}[] = [
  {
    key: "A",
    title: "Line-item checkboxes",
    note: "Fastest for support agents: tick items, total updates",
    preview: "a-int-142.preview.acme.dev",
  },
  {
    key: "B",
    title: "Amount slider + reason",
    note: "Flexible amount, needs a reason; easier to over-refund",
    preview: "b-int-142.preview.acme.dev",
  },
  {
    key: "C",
    title: "Guided refund wizard",
    note: "3 steps with a review screen; best audit trail, slower",
    preview: "c-int-142.preview.acme.dev",
  },
]

export interface Pin {
  id: string
  variant: VariantKey
  route: ChoiceRoute
  x: number
  y: number
  who: string
  text: string
}

export const PINS: Pin[] = [
  {
    id: "p1",
    variant: "A",
    route: "/orders/:id",
    x: 22,
    y: 64,
    who: "lena (support lead)",
    text: "Can we select all items with one click? Most refunds are full lines.",
  },
  {
    id: "p2",
    variant: "B",
    route: "/orders/:id",
    x: 70,
    y: 46,
    who: "maria",
    text: "Slider can exceed the refundable balance on mobile, clamp it.",
  },
  {
    id: "p3",
    variant: "C",
    route: "/orders/:id/refund",
    x: 50,
    y: 28,
    who: "tom (design)",
    text: "Step 2 feels redundant when only one item is refunded.",
  },
]

export const VOTES: {
  who: string
  role: string
  variant: VariantKey
  at: string
  required?: boolean
}[] = [
  {
    who: "lena",
    role: "support lead",
    variant: "A",
    at: "08:52",
    required: true,
  },
  { who: "tom", role: "design", variant: "A", at: "09:03" },
  { who: "priya", role: "finance ops", variant: "C", at: "09:10" },
]

export const DECIDERS = ["lena (support lead)", "maria (payments owner)"]

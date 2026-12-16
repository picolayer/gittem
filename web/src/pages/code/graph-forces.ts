import {
  forceCenter,
  forceCollide,
  forceLink,
  forceManyBody,
  forceSimulation,
  forceX,
  forceY,
  type SimulationLinkDatum,
  type SimulationNodeDatum,
} from "d3-force"

export const W = 1200
export const H = 760

export type LayoutNode = SimulationNodeDatum & { id: string; r: number }
export type LayoutLink = SimulationLinkDatum<LayoutNode> & { weight?: number }

/** The force layout for the code graph. Shared by the layout worker and the live canvas (dragging). */
export function buildSimulation<
  N extends LayoutNode,
  L extends SimulationLinkDatum<N> & { weight?: number },
>(nodes: N[], links: L[]) {
  const n = nodes.length
  return forceSimulation<N>(nodes)
    .force(
      "link",
      forceLink<N, L>(links)
        .id((d) => d.id)
        .distance(
          (l) => (l.source as N).r + (l.target as N).r + (n > 60 ? 30 : 50)
        )
        .strength(0.15)
    )
    .force(
      "charge",
      forceManyBody<N>().strength((d) => -50 - d.r * 5)
    )
    .force("center", forceCenter(W / 2, H / 2))
    .force("x", forceX(W / 2).strength(0.09))
    .force("y", forceY(H / 2).strength(0.14))
    .force(
      "collide",
      forceCollide<N>((d) => d.r + 16)
    )
    .stop()
}

/** Ticks a fresh layout to rest; about 200 ticks, the same as d3's default run. */
export function settle(sim: {
  alphaMin(): number
  alphaDecay(): number
  alpha(a: number): unknown
  tick(): unknown
}) {
  const ticks = Math.ceil(
    Math.log(sim.alphaMin()) / Math.log(1 - sim.alphaDecay())
  )
  sim.alpha(1)
  for (let i = 0; i < ticks; i++) sim.tick()
}

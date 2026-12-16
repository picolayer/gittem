import path from "node:path"

export const ROOT = path.resolve(__dirname, "..", "..")
export const PORT = Number(process.env.PERF_PORT || 7431)
export const HUB = `http://127.0.0.1:${PORT}`
export const TOKEN = process.env.PERF_TOKEN || "perf-token-local-only"
export const GM = process.env.GITTEM_GM || path.join(ROOT, "target", "release", "gm")
export const RESULTS = path.join(__dirname, "..", "results")
export const STATE = path.join(RESULTS, "state.json")

/** CPU slowdown factor; budgets scale with it. */
export const THROTTLE = Number(process.env.PERF_CPU_THROTTLE || 1)

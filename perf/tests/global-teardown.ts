import fs from "node:fs"
import path from "node:path"
import { RESULTS, STATE, THROTTLE } from "./env"

/** Stops the suite's hub and node, then prints every measurement against its budget. */
export default async function globalTeardown() {
  try {
    const { pids } = JSON.parse(fs.readFileSync(STATE, "utf8"))
    for (const pid of pids) {
      try {
        process.kill(pid, "SIGTERM")
      } catch {}
    }
  } catch {}

  const file = path.join(RESULTS, "metrics.jsonl")
  if (!fs.existsSync(file)) return
  const rows = fs
    .readFileSync(file, "utf8")
    .trim()
    .split("\n")
    .map((l) => JSON.parse(l))
  const w = Math.max(...rows.map((r) => r.name.length), 10)
  const lines = rows.map((r) => {
    const ok = r.value <= r.budget
    const pct = Math.round((r.value / r.budget) * 100)
    return `${ok ? "  ok " : "  SLOW"}  ${r.name.padEnd(w)}  ${fmt(r.value, r.unit).padStart(9)}  / ${fmt(r.budget, r.unit).padStart(9)}  (${pct}%)`
  })
  const slow = rows.filter((r) => r.value > r.budget).length
  console.log(
    `\nPerformance budgets${THROTTLE > 1 ? ` (CPU ${THROTTLE}x slower)` : ""}: ${rows.length - slow}/${rows.length} within budget\n` +
      lines.join("\n") +
      "\n",
  )
}

function fmt(v: number, unit: string) {
  if (unit === "ms") return `${v.toFixed(v < 10 ? 1 : 0)} ms`
  if (unit === "kB") return `${v.toFixed(0)} kB`
  return `${+v.toFixed(3)} ${unit}`
}

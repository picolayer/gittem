/** Sample data for device and service telemetry that agents can read through integrations. */

export const TELEMETRY_SOURCES = [
  {
    group: "Devices",
    name: "Robot fleet",
    via: "gittem OTA agent",
    detail: "1,240 robots · logs, metrics, crash dumps",
    status: "streaming",
  },
  {
    group: "Devices",
    name: "Jetson cells",
    via: "Mender",
    detail: "86 edge devices · journald + metrics",
    status: "streaming",
  },
  {
    group: "Services",
    name: "orders-api",
    via: "Kubernetes · prod-eu",
    detail: "41 pods · stdout + OTel",
    status: "streaming",
  },
  {
    group: "Services",
    name: "fleet-control",
    via: "AWS ECS · prod-us",
    detail: "CloudWatch Logs + metrics",
    status: "streaming",
  },
  {
    group: "Providers",
    name: "Datadog",
    via: "API key (read-only)",
    detail: "logs, APM, monitors",
    status: "connected",
  },
  {
    group: "Providers",
    name: "Grafana Loki / Prometheus",
    via: "self-hosted",
    detail: "LogQL + PromQL",
    status: "connected",
  },
  {
    group: "Providers",
    name: "Sentry",
    via: "OAuth",
    detail: "errors + releases",
    status: "connected",
  },
  {
    group: "Providers",
    name: "AWS CloudWatch",
    via: "IAM role, read-only",
    detail: "3 accounts",
    status: "lagging 2m",
  },
] as const

export type Level = "debug" | "info" | "warn" | "error"

export interface LogLine {
  id: string
  at: string
  device: string
  release: string
  level: Level
  unit: string
  msg: string
}

export const LOGS: LogLine[] = [
  {
    id: "l1",
    at: "09:31:02.114",
    device: "robot-17",
    release: "2.4.0",
    level: "info",
    unit: "ota",
    msg: "booted slot B (2.4.0), starting self-test",
  },
  {
    id: "l2",
    at: "09:31:02.870",
    device: "robot-17",
    release: "2.4.0",
    level: "info",
    unit: "kernel",
    msg: "rplidar_s2: probing /dev/ttyUSB0 at 1000000 baud",
  },
  {
    id: "l3",
    at: "09:31:05.871",
    device: "robot-17",
    release: "2.4.0",
    level: "warn",
    unit: "lidar",
    msg: "no scan in 3000 ms (driver 1.12.0, expected baud 256000 on AMR-300 rev C)",
  },
  {
    id: "l4",
    at: "09:31:08.902",
    device: "robot-17",
    release: "2.4.0",
    level: "error",
    unit: "selftest",
    msg: "lidar check FAILED after 2 retries; 7/9 checks passed",
  },
  {
    id: "l5",
    at: "09:31:09.010",
    device: "robot-17",
    release: "2.4.0",
    level: "error",
    unit: "ota",
    msg: "self-test failed, marking slot B bad and rebooting into slot A",
  },
  {
    id: "l6",
    at: "09:31:40.552",
    device: "robot-17",
    release: "2.3.4",
    level: "info",
    unit: "ota",
    msg: "booted slot A (2.3.4), self-test 9/9, reported rolled back",
  },
  {
    id: "l7",
    at: "09:33:14.220",
    device: "robot-52",
    release: "2.4.0",
    level: "info",
    unit: "lidar",
    msg: "rplidar_s2: scan ok at 256000 baud (AMR-200 rev B)",
  },
  {
    id: "l8",
    at: "09:35:51.004",
    device: "robot-52",
    release: "2.4.0",
    level: "info",
    unit: "nav",
    msg: "relocalized after wheel slip in 0.42 s (was 1.9 s)",
  },
  {
    id: "l9",
    at: "09:38:09.330",
    device: "robot-204",
    release: "2.4.0",
    level: "warn",
    unit: "lidar",
    msg: "no scan in 3000 ms (driver 1.12.0, expected baud 256000 on AMR-300 rev C)",
  },
  {
    id: "l10",
    at: "09:38:12.400",
    device: "robot-204",
    release: "2.4.0",
    level: "error",
    unit: "selftest",
    msg: "lidar check FAILED after 2 retries; rolling back",
  },
  {
    id: "l11",
    at: "09:39:47.118",
    device: "robot-113",
    release: "2.4.0",
    level: "warn",
    unit: "battery",
    msg: "pack temp 49.6 °C under load, throttling drive current to 80%",
  },
  {
    id: "l12",
    at: "09:40:31.774",
    device: "orders-api",
    release: "1.38.2",
    level: "info",
    unit: "http",
    msg: "POST /v1/orders 201 · 38 ms · key=k_live_••••91af",
  },
  {
    id: "l13",
    at: "09:40:55.002",
    device: "robot-388",
    release: "2.4.0",
    level: "error",
    unit: "watchdog",
    msg: "no heartbeat from nav_core for 10 s, resetting",
  },
  {
    id: "l14",
    at: "09:41:02.640",
    device: "orders-api",
    release: "1.38.2",
    level: "warn",
    unit: "http",
    msg: "429 rate limited · customer=[redacted email] · plan=starter",
  },
]

export const METRICS = [
  {
    name: "CPU temp",
    unit: "°C",
    value: "61.4",
    delta: "+3.8 vs 2.3.4",
    tone: "warning",
    series: [52, 53, 53, 54, 55, 54, 56, 57, 58, 58, 60, 61, 61, 62, 61],
  },
  {
    name: "Battery drain",
    unit: "%/h",
    value: "11.2",
    delta: "−0.6 vs 2.3.4",
    tone: "success",
    series: [
      12.1, 12, 11.9, 12, 11.8, 11.7, 11.6, 11.7, 11.5, 11.4, 11.4, 11.3, 11.2,
      11.3, 11.2,
    ],
  },
  {
    name: "orders-api p99",
    unit: "ms",
    value: "142",
    delta: "gate < 250",
    tone: "default",
    series: [
      130, 128, 135, 140, 138, 152, 147, 139, 141, 136, 144, 140, 139, 145, 142,
    ],
  },
  {
    name: "Self-test failures",
    unit: "/h",
    value: "3",
    delta: "all AMR-300 rev C",
    tone: "destructive",
    series: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 2, 2, 3],
  },
] as const

export const AGENT_GRANTS = [
  {
    agent: "fleet-sre",
    scope: "logs + metrics · Robot fleet, Jetson cells",
    limit: "read-only · 7 days back",
    ttl: "standing",
    reads: 1840,
  },
  {
    agent: "claude-impl",
    scope: "logs · robots in active rollouts of its intents",
    limit: "read-only · per-intent",
    ttl: "until INT-161 closes",
    reads: 212,
  },
  {
    agent: "perf-reviewer",
    scope: "metrics · orders-api, fleet-control",
    limit: "aggregates only",
    ttl: "standing",
    reads: 96,
  },
  {
    agent: "security-reviewer",
    scope: "Sentry + audit logs",
    limit: "read-only",
    ttl: "8h, approved by maria",
    reads: 14,
  },
] as const

export const REDACTION = [
  "Secrets and tokens (API keys, JWTs, AWS keys) masked before agents see a line",
  "PII: emails, phone numbers, customer names → [redacted …]",
  "Camera frames and maps from robots never leave the site",
  "Every read is logged to the event log with agent, query and lines returned",
]

export const AGENT_QUERY = {
  agent: "fleet-sre",
  question: "Why did robot-17 fail the 2.4.0 update?",
  scanned: "1,204 lines from 124 robots · 3 sources · 0.8 s",
  answer: [
    "robot-17 rolled back because the lidar self-test timed out. The new rplidar driver (1.12.0) in 2.4.0 opens the port at 1,000,000 baud, but AMR-300 rev C units ship with an S2 that only answers at 256,000.",
    "All 3 rollbacks in wave 2 are AMR-300 rev C. AMR-200 robots on 2.4.0 scan fine at 256,000 baud. robot-388's watchdog reset happens right after the same lidar timeout, so it is likely the same cause.",
    "Suggested fix: pin the baud rate per hardware revision in the device tree (INT-163 drafted), and exclude AMR-300 rev C from wave 3 until it ships.",
  ],
  cites: ["l2", "l3", "l4", "l5", "l7", "l9", "l10"],
}

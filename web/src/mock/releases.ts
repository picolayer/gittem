/** Sample data for releases built from stored artifacts and rollouts to deploy targets (incl. a robot fleet). */

export type ArtifactKind = "firmware" | "container" | "binary" | "model" | "app"

export interface Release {
  version: string
  name: string
  kind: ArtifactKind
  artifact: string
  size: string
  digest: string
  signed: string
  sbom: string
  built: string
  status: "rolling out" | "released" | "draft" | "rolled back"
  targets: string[]
  changelog: { intent: string; title: string }[]
}

export const RELEASES: Release[] = [
  {
    version: "2.4.0",
    name: "robot-fw",
    kind: "firmware",
    artifact: "robot-fw-2.4.0-arm64.swu",
    size: "412 MB",
    digest: "sha256:5c1e…9a04",
    signed: "cosign · acme-release key",
    sbom: "SPDX · 1,284 components",
    built: "Mon 18:40 from acme/robot-fw@a91c3e0",
    status: "rolling out",
    targets: ["Robot fleet"],
    changelog: [
      {
        intent: "INT-161",
        title: "Faster SLAM relocalization after wheel slip",
      },
      { intent: "INT-158", title: "Battery thermal throttling at 55 °C" },
      { intent: "INT-155", title: "Gripper calibration stored per device" },
      { intent: "INT-149", title: "OTA delta updates (A/B partitions)" },
    ],
  },
  {
    version: "1.38.2",
    name: "orders-api",
    kind: "container",
    artifact: "ghcr.io/acme/api:1.38.2",
    size: "38 MB",
    digest: "sha256:51bd…07c3",
    signed: "cosign · keyless (gittem OIDC)",
    sbom: "CycloneDX · 412 components",
    built: "today 09:02 from acme/api@7e21c04",
    status: "released",
    targets: ["Kubernetes · prod-eu", "AWS ECS · prod-us"],
    changelog: [
      { intent: "INT-139", title: "Rate-limit the public orders API" },
      { intent: "INT-140", title: "Admin search by email" },
    ],
  },
  {
    version: "0.9.0",
    name: "grasp-policy",
    kind: "model",
    artifact: "grasp-policy-0.9.0.onnx",
    size: "1.3 GB",
    digest: "sha256:e7f0…1d2b",
    signed: "cosign · acme-ml key",
    sbom: "model card + dataset manifest",
    built: "Sun 22:15 from acme/ml@0d4b7aa · eval 94.1%",
    status: "draft",
    targets: ["Robot fleet", "Edge · Jetson cells"],
    changelog: [
      { intent: "INT-157", title: "Grasp policy trained on 40k new episodes" },
    ],
  },
  {
    version: "3.2.0",
    name: "fleet-cli",
    kind: "binary",
    artifact: "fleet-cli-3.2.0-{darwin,linux}-{arm64,x64}",
    size: "4 × 11 MB",
    digest: "sha256:2a90…c3e8",
    signed: "Apple notarized · cosign",
    sbom: "SPDX · 96 components",
    built: "Fri 11:20 from acme/fleet-cli@b3d82f1",
    status: "released",
    targets: ["Homebrew tap", "GitHub Releases"],
    changelog: [
      { intent: "INT-146", title: "fleet logs --follow across sites" },
    ],
  },
  {
    version: "5.12.0",
    name: "operator-app",
    kind: "app",
    artifact: "operator-app-5.12.0.ipa / .aab",
    size: "64 MB",
    digest: "sha256:91ff…6b77",
    signed: "App Store + Play signing",
    sbom: "CycloneDX · 610 components",
    built: "Thu 15:05 from acme/operator-app@4c0e19d",
    status: "released",
    targets: ["App Store", "Google Play"],
    changelog: [
      { intent: "INT-144", title: "Live robot map in the operator app" },
    ],
  },
]

export const DEPLOY_TARGETS = [
  {
    name: "Robot fleet",
    via: "gittem OTA agent",
    detail: "1,240 robots · 6 sites · 3 models",
    status: "rollout paused",
  },
  {
    name: "Kubernetes · prod-eu",
    via: "Argo CD / kubectl",
    detail: "3 clusters · 41 deployments",
    status: "healthy",
  },
  {
    name: "AWS ECS · prod-us",
    via: "AWS integration",
    detail: "12 services · Fargate",
    status: "healthy",
  },
  {
    name: "Edge · Jetson cells",
    via: "Mender / Balena / AWS IoT Greengrass",
    detail: "86 devices · 4 factories",
    status: "healthy",
  },
  {
    name: "App stores",
    via: "App Store Connect · Play Console",
    detail: "TestFlight + internal track",
    status: "in review",
  },
  {
    name: "Homebrew / GitHub Releases",
    via: "release integration",
    detail: "4 platforms",
    status: "healthy",
  },
] as const

export const ROLLOUT = {
  release: "robot-fw 2.4.0",
  from: "2.3.4",
  target: "Robot fleet",
  started: "today 07:30",
  waves: [
    {
      name: "Wave 1 · canary",
      pct: 1,
      devices: 12,
      done: 12,
      failed: 0,
      state: "done",
    },
    {
      name: "Wave 2",
      pct: 10,
      devices: 124,
      done: 81,
      failed: 3,
      state: "paused",
    },
    {
      name: "Wave 3",
      pct: 100,
      devices: 1104,
      done: 0,
      failed: 0,
      state: "pending",
    },
  ],
  gates: [
    {
      name: "Rollback rate ≤ 2% per wave",
      status: "fail",
      detail: "3 of 124 (2.4%) rolled back · rollout paused at 09:41",
    },
    {
      name: "Boot + self-test within 5 min",
      status: "pass",
      detail: "p95 3m 12s",
    },
    {
      name: "Navigation error rate ≤ baseline +10%",
      status: "pass",
      detail: "+2.1% vs 2.3.4",
    },
    {
      name: "Battery temp ≤ 50 °C under load",
      status: "running",
      detail: "soaking 2h of 4h",
    },
    {
      name: "Only charging & idle robots update",
      status: "pass",
      detail: "policy: no updates during missions",
    },
  ],
  sites: [
    {
      site: "Berlin DC-2",
      models: { "AMR-200": 220, "AMR-300": 140, "Picker-X": 40 },
    },
    {
      site: "Rotterdam",
      models: { "AMR-200": 180, "AMR-300": 60, "Picker-X": 0 },
    },
    {
      site: "Austin",
      models: { "AMR-200": 260, "AMR-300": 120, "Picker-X": 70 },
    },
    { site: "Osaka", models: { "AMR-200": 0, "AMR-300": 90, "Picker-X": 60 } },
  ],
} as const

export type DeviceStatus =
  | "downloading"
  | "installing"
  | "verifying"
  | "healthy"
  | "rolled back"
  | "waiting"

export interface Device {
  id: string
  site: string
  model: string
  wave: number
  status: DeviceStatus
  progress: number
  detail: string
  seen: string
}

export const DEVICES: Device[] = [
  {
    id: "robot-17",
    site: "Berlin DC-2",
    model: "AMR-300",
    wave: 2,
    status: "rolled back",
    progress: 100,
    detail: "self-test failed: lidar driver timeout → booted slot A (2.3.4)",
    seen: "12s ago",
  },
  {
    id: "robot-204",
    site: "Austin",
    model: "AMR-300",
    wave: 2,
    status: "rolled back",
    progress: 100,
    detail: "self-test failed: lidar driver timeout",
    seen: "40s ago",
  },
  {
    id: "robot-388",
    site: "Austin",
    model: "AMR-300",
    wave: 2,
    status: "rolled back",
    progress: 100,
    detail: "watchdog reset during verify",
    seen: "1m ago",
  },
  {
    id: "robot-52",
    site: "Berlin DC-2",
    model: "AMR-200",
    wave: 2,
    status: "verifying",
    progress: 92,
    detail: "self-test 7/9 · nav smoke run",
    seen: "3s ago",
  },
  {
    id: "robot-61",
    site: "Rotterdam",
    model: "AMR-200",
    wave: 2,
    status: "installing",
    progress: 64,
    detail: "writing slot B (delta 38 MB)",
    seen: "2s ago",
  },
  {
    id: "robot-90",
    site: "Osaka",
    model: "Picker-X",
    wave: 2,
    status: "downloading",
    progress: 31,
    detail: "128 KB/s on site uplink",
    seen: "5s ago",
  },
  {
    id: "robot-113",
    site: "Austin",
    model: "AMR-200",
    wave: 2,
    status: "healthy",
    progress: 100,
    detail: "2.4.0 · 41 min on new firmware",
    seen: "4s ago",
  },
  {
    id: "robot-08",
    site: "Berlin DC-2",
    model: "AMR-200",
    wave: 1,
    status: "healthy",
    progress: 100,
    detail: "2.4.0 · 2h 10m · 3 missions",
    seen: "1s ago",
  },
  {
    id: "robot-140",
    site: "Rotterdam",
    model: "AMR-300",
    wave: 2,
    status: "waiting",
    progress: 0,
    detail: "on a mission · updates when idle",
    seen: "6s ago",
  },
]

export const ROLLOUT_EVENTS = [
  {
    at: "09:41:07",
    source: "gittem",
    kind: "warn",
    text: "Gate failed: rollback rate 2.4% > 2%. Rollout paused automatically. On-call and #robot-fw notified.",
  },
  {
    at: "09:40:55",
    source: "robot-388",
    kind: "error",
    text: "Watchdog reset during verify. Bootloader fell back to slot A (2.3.4).",
  },
  {
    at: "09:38:12",
    source: "robot-204",
    kind: "error",
    text: "Self-test failed: lidar driver timeout (rplidar_s2: no scan in 3000 ms). Rolled back.",
  },
  {
    at: "09:31:40",
    source: "robot-17",
    kind: "error",
    text: "Self-test failed: lidar driver timeout. Rolled back to 2.3.4, device healthy on old firmware.",
  },
  {
    at: "09:12:03",
    source: "OTA agent",
    kind: "info",
    text: "Wave 2 started: 124 robots in 4 sites, only charging or idle robots.",
  },
  {
    at: "09:11:58",
    source: "gittem",
    kind: "ok",
    text: "Wave 1 passed all gates after 90 min soak (12/12 healthy).",
  },
  {
    at: "07:30:00",
    source: "gittem",
    kind: "info",
    text: "Release robot-fw 2.4.0 signed and published. Wave 1 started (12 canary robots, Berlin DC-2).",
  },
] as const

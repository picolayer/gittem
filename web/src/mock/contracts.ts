export type SyncStatus = "in sync" | "drifted" | "regenerate"
export type Lang = "TS" | "Python" | "Go" | "Rust"

export interface Contract {
  id: string
  name: string
  kind: "Postgres schema" | "OpenAPI" | "protobuf" | "Zod"
  source: string
  tool: string
  repo: string
  version: string
  consumers: { lang: Lang; target: string; repo: string; status: SyncStatus }[]
  change?: {
    level: "compatible" | "breaking" | "dangerous"
    text: string
    intent?: string
  }
}

export const CONTRACTS: Contract[] = [
  {
    id: "db",
    name: "acme_db",
    kind: "Postgres schema",
    source: "migrations/ (sqlx) · 0042_drop_legacy_ref.sql",
    tool: "sqlx migrate + Drizzle introspect",
    repo: "acme/api",
    version: "0042",
    consumers: [
      {
        lang: "Rust",
        target: "crates/db/src/models.rs",
        repo: "acme/api",
        status: "in sync",
      },
      {
        lang: "TS",
        target: "admin/src/db/schema.ts (Drizzle)",
        repo: "acme/admin",
        status: "drifted",
      },
      {
        lang: "Python",
        target: "analytics/models.py (Pydantic)",
        repo: "acme/data",
        status: "regenerate",
      },
    ],
    change: {
      level: "breaking",
      text: "dropped column orders.legacy_ref — used by 3 consumers in 2 repos",
      intent: "INT-151",
    },
  },
  {
    id: "orders-api",
    name: "orders-api",
    kind: "OpenAPI",
    source: "api/openapi/orders.yaml · 3.1",
    tool: "openapi-generator · oapi-codegen",
    repo: "acme/api",
    version: "v2.7.0",
    consumers: [
      {
        lang: "TS",
        target: "@acme/orders-client",
        repo: "acme/admin",
        status: "in sync",
      },
      {
        lang: "Python",
        target: "acme_orders (pip)",
        repo: "acme/data",
        status: "in sync",
      },
      {
        lang: "Go",
        target: "pkg/ordersclient",
        repo: "acme/edge",
        status: "regenerate",
      },
    ],
    change: {
      level: "compatible",
      text: "added optional field refund.reason · new endpoint POST /orders/{id}/refunds",
      intent: "INT-142",
    },
  },
  {
    id: "events",
    name: "events.proto",
    kind: "protobuf",
    source: "proto/acme/events/v1/events.proto · buf",
    tool: "buf generate",
    repo: "acme/api",
    version: "v1",
    consumers: [
      {
        lang: "Rust",
        target: "crates/events (prost)",
        repo: "acme/api",
        status: "in sync",
      },
      {
        lang: "Go",
        target: "gen/events/v1",
        repo: "acme/edge",
        status: "in sync",
      },
      {
        lang: "TS",
        target: "@acme/events (ts-proto)",
        repo: "acme/admin",
        status: "drifted",
      },
    ],
    change: {
      level: "dangerous",
      text: "protobuf field 4 renumbered (OrderRefunded.amount_cents 4 → 6) — old readers misread data",
      intent: "INT-153",
    },
  },
  {
    id: "checkout",
    name: "checkout",
    kind: "Zod",
    source: "web/src/schemas/checkout.ts",
    tool: "zod-to-json-schema → datamodel-code-generator",
    repo: "acme/web",
    version: "—",
    consumers: [
      {
        lang: "Python",
        target: "risk/checkout_schema.py",
        repo: "acme/data",
        status: "in sync",
      },
      {
        lang: "Go",
        target: "edge/checkout.schema.json",
        repo: "acme/edge",
        status: "in sync",
      },
    ],
  },
]

export const MIGRATION_LINT = [
  {
    file: "0042_drop_legacy_ref.sql",
    check: "Data loss",
    level: "fail",
    detail:
      "DROP COLUMN orders.legacy_ref still read by admin + analytics. Expand/contract: stop reads first (INT-151 step 1).",
  },
  {
    file: "0041_refunded_cents.sql",
    check: "Lock risk",
    level: "pass",
    detail:
      "ADD COLUMN … DEFAULT 0 is metadata-only on Postgres 17. No table rewrite.",
  },
  {
    file: "0041_refunded_cents.sql",
    check: "Reversible",
    level: "pass",
    detail: "down migration present and tested on Neon branch int-142",
  },
  {
    file: "0040_orders_status_idx.sql",
    check: "Lock risk",
    level: "warn",
    detail:
      "CREATE INDEX without CONCURRENTLY locks writes on orders (≈ 2.1M rows, ~14s).",
  },
  {
    file: "0040_orders_status_idx.sql",
    check: "Deploy order",
    level: "pass",
    detail: "Runs before INT-139 deploy; no code depends on it yet.",
  },
] as const

export const API_ENVS = ["local", "preview-INT-148", "staging"] as const
export type ApiEnv = (typeof API_ENVS)[number]

export interface ApiRequest {
  id: string
  method: "GET" | "POST" | "PATCH" | "DELETE"
  path: string
  name: string
  status: number
  ms: number
  asserts: { passed: number; total: number }
}

export const API_COLLECTION = {
  name: "orders-api",
  from: "generated from api/openapi/orders.yaml · v2.7.0",
  requests: [
    {
      id: "list",
      method: "GET",
      path: "/v1/orders?status=paid",
      name: "List paid orders",
      status: 200,
      ms: 42,
      asserts: { passed: 4, total: 4 },
    },
    {
      id: "get",
      method: "GET",
      path: "/v1/orders/{id}",
      name: "Get order",
      status: 200,
      ms: 18,
      asserts: { passed: 3, total: 3 },
    },
    {
      id: "refund",
      method: "POST",
      path: "/v1/orders/{id}/refunds",
      name: "Partial refund",
      status: 201,
      ms: 236,
      asserts: { passed: 5, total: 5 },
    },
    {
      id: "refund-over",
      method: "POST",
      path: "/v1/orders/{id}/refunds",
      name: "Refund over balance → 422",
      status: 422,
      ms: 31,
      asserts: { passed: 2, total: 2 },
    },
    {
      id: "patch",
      method: "PATCH",
      path: "/v1/refunds/{id}",
      name: "Update refund amount",
      status: 200,
      ms: 27,
      asserts: { passed: 1, total: 2 },
    },
    {
      id: "cancel",
      method: "DELETE",
      path: "/v1/orders/{id}",
      name: "Cancel order",
      status: 204,
      ms: 54,
      asserts: { passed: 2, total: 2 },
    },
  ] satisfies ApiRequest[],
}

export const API_EXCHANGE = {
  request: `POST /v1/orders/ord_8f2k/refunds
Authorization: Bearer {{secrets.ORDERS_API_TOKEN}}
Idempotency-Key: rf_3c91
Content-Type: application/json

{
  "lines": [{ "line_id": "li_22", "qty": 1 }],
  "reason": "damaged"
}`,
  response: `HTTP/1.1 201 Created
content-type: application/json
x-request-id: 01JF8Q…

{
  "id": "rf_7d10",
  "order_id": "ord_8f2k",
  "amount_cents": 2499,
  "currency": "EUR",
  "status": "pending",
  "reason": "damaged"
}`,
  asserts: [
    { text: "status == 201", ok: true },
    { text: "body matches schema Refund (OpenAPI)", ok: true },
    { text: "amount_cents == line total incl. tax", ok: true },
    { text: "ledger balances (db check)", ok: true },
    { text: "p95 < 300ms", ok: true },
  ],
}

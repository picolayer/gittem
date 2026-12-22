# Features over time

Made by `history.py` from `history.jsonl`: don't edit by hand. Each day's row carries every repository's latest result up to that day; `repos` says how many it covers. Commits marked `~` are dated, not recorded by the run.

## Work that breaks other work (`breaks`)

| day | gm | repos | removals detected (median repo) | same 15 repos | flagged in both worktrees | untracked use flagged | flagged after |
|---|---|---|---|---|---|---|---|
| 2026-12-19 | `861533e`, `658ff9a`, `1d1eb90` ~ | 15 | 95.6% | 95.6% | 11 of 15 | 11 of 15 | 6.0 s |
| 2026-12-20 | `446d60f` ~ | 15 | 94.4% | 94.4% | 15 of 15 | 15 of 15 | 6.0 s |
| 2026-12-21 | `615f388+`, `315b4a1`, `43a1033` | 39 | 93.9% | 97.4% | 38 of 39 | 38 of 39 | 6.0 s |

| repository | removals detected (median repo): first | latest | check |
|---|---|---|---|
| axum | 92.4% (2026-12-21) | 92.4% (2026-12-21) | pass |
| caddy | 84.3% (2026-12-19) | 98.6% (2026-12-21) | pass |
| celery | 99.4% (2026-12-21) | 99.4% (2026-12-21) | pass |
| curl | 67.9% (2026-12-21) | 98.0% (2026-12-21) | pass |
| django | 86.4% (2026-12-19) | 99.2% (2026-12-21) | pass |
| docusaurus | 79.5% (2026-12-19) | 97.4% (2026-12-21) | pass |
| eshop | 87.0% (2026-12-21) | 93.6% (2026-12-21) | pass |
| excalidraw | 87.3% (2026-12-21) | 91.2% (2026-12-21) | pass |
| express | 80.6% (2026-12-21) | 93.6% (2026-12-21) | pass |
| fastapi | 98.6% (2026-12-21) | 98.6% (2026-12-21) | pass |
| flask | 90.8% (2026-12-21) | 90.8% (2026-12-21) | pass |
| gin | 99.0% (2026-12-21) | 99.9% (2026-12-21) | pass |
| gitea | 93.6% (2026-12-21) | 93.7% (2026-12-21) | pass |
| gson | – (2026-12-19) | 98.1% (2026-12-21) | pass |
| guava | 75.8% (2026-12-21) | 90.7% (2026-12-21) | – |
| helix | 95.0% (2026-12-21) | 95.0% (2026-12-21) | pass |
| hono | 89.5% (2026-12-21) | 92.1% (2026-12-21) | pass |
| hugo | 71.5% (2026-12-21) | 75.8% (2026-12-21) | pass |
| jekyll | 80.0% (2026-12-19) | 87.1% (2026-12-21) | pass |
| jellyfin | 0.0% (2026-12-19) | 97.8% (2026-12-21) | pass |
| koel | 93.9% (2026-12-21) | 93.9% (2026-12-21) | pass |
| ktor | 96.7% (2026-12-21) | 99.8% (2026-12-21) | pass |
| laravel | 50.0% (2026-12-19) | 100.0% (2026-12-21) | pass |
| mastodon | 86.6% (2026-12-21) | 86.6% (2026-12-21) | pass |
| microservices-demo | 92.6% (2026-12-21) | 94.2% (2026-12-21) | pass |
| nest | 78.3% (2026-12-21) | 92.6% (2026-12-21) | pass |
| okhttp | – (2026-12-19) | 100.0% (2026-12-21) | pass |
| preact | 74.0% (2026-12-19) | 96.6% (2026-12-21) | pass |
| prometheus | 84.9% (2026-12-19) | 97.8% (2026-12-21) | pass |
| pydantic | 89.3% (2026-12-21) | 89.3% (2026-12-21) | pass |
| redis | 76.3% (2026-12-19) | 89.4% (2026-12-21) | pass |
| ripgrep | 96.5% (2026-12-21) | 96.5% (2026-12-21) | pass |
| ruff | 81.4% (2026-12-19) | 93.3% (2026-12-21) | pass |
| scikit-learn | 50.4% (2026-12-19) | 95.0% (2026-12-21) | pass |
| sinatra | 82.7% (2026-12-21) | 82.7% (2026-12-21) | pass |
| spring-petclinic | 95.0% (2026-12-21) | 99.1% (2026-12-21) | pass |
| tokio | 85.6% (2026-12-19) | 91.6% (2026-12-21) | pass |
| vite | 91.6% (2026-12-21) | 92.9% (2026-12-21) | pass |
| vue-core | 75.9% (2026-12-19) | 91.9% (2026-12-21) | pass |

## Hooks and index speed (`latency`)

| day | gm | repos | after-edit answer (median p50) | same 17 repos | slowest after-edit | session start | cold index | within budget |
|---|---|---|---|---|---|---|---|---|
| 2026-12-19 | `9b8f018`, `658ff9a` ~ | 17 | 7 ms | 7 ms | 79 ms | 147 ms | 191 ms | 15 of 17 |
| 2026-12-21 | `033f864`, `033f864+`, `615f388` | 41 | 7 ms | 7 ms | 66 ms | 149 ms | 221 ms | 41 of 41 |

| repository | after-edit answer (median p50): first | latest | check |
|---|---|---|---|
| axum | 12 ms (2026-12-21) | 8 ms (2026-12-21) | pass |
| caddy | 7 ms (2026-12-19) | 6 ms (2026-12-21) | pass |
| celery | 7 ms (2026-12-21) | 5 ms (2026-12-21) | pass |
| curl | 7 ms (2026-12-21) | 7 ms (2026-12-21) | pass |
| django | 6 ms (2026-12-19) | 9 ms (2026-12-21) | pass |
| docusaurus | 8 ms (2026-12-19) | 7 ms (2026-12-21) | pass |
| eshop | 6 ms (2026-12-21) | 6 ms (2026-12-21) | pass |
| excalidraw | 6 ms (2026-12-21) | 29 ms (2026-12-21) | pass |
| express | 7 ms (2026-12-21) | 6 ms (2026-12-21) | pass |
| fastapi | 7 ms (2026-12-21) | 7 ms (2026-12-21) | pass |
| flask | 6 ms (2026-12-21) | 6 ms (2026-12-21) | pass |
| gin | 7 ms (2026-12-21) | 6 ms (2026-12-21) | pass |
| gitea | 7 ms (2026-12-21) | 12 ms (2026-12-21) | pass |
| gson | – (2026-12-19) | 7 ms (2026-12-21) | pass |
| guava | 10 ms (2026-12-21) | 13 ms (2026-12-21) | pass |
| helix | 8 ms (2026-12-21) | 8 ms (2026-12-21) | pass |
| hono | 6 ms (2026-12-21) | 5 ms (2026-12-21) | pass |
| hugo | 6 ms (2026-12-21) | 6 ms (2026-12-21) | pass |
| jekyll | 32 ms (2026-12-19) | 6 ms (2026-12-21) | pass |
| jellyfin | 6 ms (2026-12-19) | 14 ms (2026-12-21) | pass |
| koel | 10 ms (2026-12-21) | 6 ms (2026-12-21) | pass |
| ktor | 9 ms (2026-12-21) | 9 ms (2026-12-21) | pass |
| kubernetes | 7 ms (2026-12-19) | 7 ms (2026-12-21) | pass |
| laravel | 84 ms (2026-12-19) | 6 ms (2026-12-21) | pass |
| mastodon | 10 ms (2026-12-21) | 11 ms (2026-12-21) | pass |
| microservices-demo | 7 ms (2026-12-21) | 7 ms (2026-12-21) | pass |
| nest | 8 ms (2026-12-21) | 6 ms (2026-12-21) | pass |
| okhttp | – (2026-12-19) | 6 ms (2026-12-21) | pass |
| preact | 6 ms (2026-12-19) | 6 ms (2026-12-21) | pass |
| prometheus | 7 ms (2026-12-19) | 7 ms (2026-12-21) | pass |
| pydantic | 7 ms (2026-12-21) | 7 ms (2026-12-21) | pass |
| redis | 6 ms (2026-12-19) | 7 ms (2026-12-21) | pass |
| ripgrep | 15 ms (2026-12-21) | 6 ms (2026-12-21) | pass |
| ruff | 7 ms (2026-12-19) | 8 ms (2026-12-21) | pass |
| scikit-learn | 7 ms (2026-12-19) | 6 ms (2026-12-21) | pass |
| sinatra | 8 ms (2026-12-21) | 8 ms (2026-12-21) | pass |
| spring-petclinic | 11 ms (2026-12-21) | 11 ms (2026-12-21) | pass |
| tokio | 7 ms (2026-12-19) | 6 ms (2026-12-21) | pass |
| vite | 8 ms (2026-12-21) | 6 ms (2026-12-21) | pass |
| vscode | 7 ms (2026-12-19) | 7 ms (2026-12-21) | pass |
| vue-core | 6 ms (2026-12-19) | 7 ms (2026-12-21) | pass |

## Every use of a name (`references`)

| day | gm | repos | answers matching the scan | same 17 repos | answer time |
|---|---|---|---|---|---|
| 2026-12-20 | `4b05c61`, `0351637`, `446d60f` ~ | 17 | 102 of 102 | 102 of 102 | 0.46 s |
| 2026-12-21 | `033f864`, `033f864+`, `615f388` | 41 | 244 of 244 | 102 of 102 | 0.24 s |

| repository | answers matching the scan: first | latest | check |
|---|---|---|---|
| axum | 6 of 6 (2026-12-21) | 6 of 6 (2026-12-21) | pass |
| caddy | 6 of 6 (2026-12-20) | 6 of 6 (2026-12-21) | pass |
| celery | 6 of 6 (2026-12-21) | 6 of 6 (2026-12-21) | pass |
| curl | 6 of 6 (2026-12-21) | 6 of 6 (2026-12-21) | pass |
| django | 6 of 6 (2026-12-20) | 6 of 6 (2026-12-21) | pass |
| docusaurus | 6 of 6 (2026-12-20) | 6 of 6 (2026-12-21) | pass |
| eshop | 6 of 6 (2026-12-21) | 6 of 6 (2026-12-21) | pass |
| excalidraw | 6 of 6 (2026-12-21) | 6 of 6 (2026-12-21) | pass |
| express | 6 of 6 (2026-12-21) | 6 of 6 (2026-12-21) | pass |
| fastapi | 6 of 6 (2026-12-21) | 6 of 6 (2026-12-21) | pass |
| flask | 6 of 6 (2026-12-21) | 6 of 6 (2026-12-21) | pass |
| gin | 6 of 6 (2026-12-21) | 6 of 6 (2026-12-21) | pass |
| gitea | 6 of 6 (2026-12-21) | 6 of 6 (2026-12-21) | pass |
| gson | 0 of 0 (2026-12-20) | 6 of 6 (2026-12-21) | pass |
| guava | 6 of 6 (2026-12-21) | 4 of 4 (2026-12-21) | pass |
| helix | 6 of 6 (2026-12-21) | 6 of 6 (2026-12-21) | pass |
| hono | 6 of 6 (2026-12-21) | 6 of 6 (2026-12-21) | pass |
| hugo | 6 of 6 (2026-12-21) | 6 of 6 (2026-12-21) | pass |
| jekyll | 6 of 6 (2026-12-20) | 6 of 6 (2026-12-21) | pass |
| jellyfin | 6 of 6 (2026-12-20) | 6 of 6 (2026-12-21) | pass |
| koel | 6 of 6 (2026-12-21) | 6 of 6 (2026-12-21) | pass |
| ktor | 6 of 6 (2026-12-21) | 6 of 6 (2026-12-21) | pass |
| kubernetes | 6 of 6 (2026-12-20) | 6 of 6 (2026-12-21) | pass |
| laravel | 0 of 0 (2026-12-20) | 6 of 6 (2026-12-21) | pass |
| mastodon | 6 of 6 (2026-12-21) | 6 of 6 (2026-12-21) | pass |
| microservices-demo | 6 of 6 (2026-12-21) | 6 of 6 (2026-12-21) | pass |
| nest | 6 of 6 (2026-12-21) | 6 of 6 (2026-12-21) | pass |
| okhttp | 0 of 0 (2026-12-20) | 6 of 6 (2026-12-21) | pass |
| preact | 6 of 6 (2026-12-20) | 6 of 6 (2026-12-21) | pass |
| prometheus | 6 of 6 (2026-12-20) | 6 of 6 (2026-12-21) | pass |
| pydantic | 6 of 6 (2026-12-21) | 6 of 6 (2026-12-21) | pass |
| redis | 6 of 6 (2026-12-20) | 6 of 6 (2026-12-21) | pass |
| ripgrep | 6 of 6 (2026-12-21) | 6 of 6 (2026-12-21) | pass |
| ruff | 6 of 6 (2026-12-20) | 6 of 6 (2026-12-21) | pass |
| scikit-learn | 6 of 6 (2026-12-20) | 6 of 6 (2026-12-21) | pass |
| sinatra | 6 of 6 (2026-12-21) | 6 of 6 (2026-12-21) | pass |
| spring-petclinic | 6 of 6 (2026-12-21) | 6 of 6 (2026-12-21) | pass |
| tokio | 6 of 6 (2026-12-20) | 6 of 6 (2026-12-21) | pass |
| vite | 6 of 6 (2026-12-21) | 6 of 6 (2026-12-21) | pass |
| vscode | 6 of 6 (2026-12-20) | 6 of 6 (2026-12-21) | pass |
| vue-core | 6 of 6 (2026-12-20) | 6 of 6 (2026-12-21) | pass |

## HTTP routes read (`routes`)

| day | gm | repos | routes found | same 17 repos | known routes found | from tests or examples |
|---|---|---|---|---|---|---|
| 2026-12-19 | `658ff9a` ~ | 17 | 456 | 456 | 3 of 3 | 0 |
| 2026-12-20 | `2475a94`, `969786a`, `51097d3` ~ | 17 | 488 | 488 | 3 of 3 | 0 |
| 2026-12-21 | `033f864`, `033f864+`, `615f388` | 41 | 3164 | 488 | 4 of 4 | 0 |

| repository | routes found: first | latest | check |
|---|---|---|---|
| axum | 4 (2026-12-21) | 0 (2026-12-21) | pass |
| caddy | 0 (2026-12-19) | 5 (2026-12-21) | pass |
| celery | 0 (2026-12-21) | 0 (2026-12-21) | pass |
| curl | 0 (2026-12-21) | 0 (2026-12-21) | pass |
| django | 0 (2026-12-19) | 0 (2026-12-21) | pass |
| docusaurus | 0 (2026-12-19) | 0 (2026-12-21) | pass |
| eshop | 44 (2026-12-21) | 44 (2026-12-21) | pass |
| excalidraw | 0 (2026-12-21) | 0 (2026-12-21) | pass |
| express | 1 (2026-12-21) | 1 (2026-12-21) | pass |
| fastapi | 483 (2026-12-21) | 483 (2026-12-21) | pass |
| flask | 0 (2026-12-21) | 0 (2026-12-21) | pass |
| gin | 18 (2026-12-21) | 18 (2026-12-21) | pass |
| gitea | 631 (2026-12-21) | 631 (2026-12-21) | pass |
| gson | 0 (2026-12-19) | 0 (2026-12-21) | pass |
| guava | 0 (2026-12-21) | 0 (2026-12-21) | pass |
| helix | 0 (2026-12-21) | 0 (2026-12-21) | pass |
| hono | 18 (2026-12-21) | 18 (2026-12-21) | pass |
| hugo | 2 (2026-12-21) | 2 (2026-12-21) | pass |
| jekyll | 0 (2026-12-19) | 0 (2026-12-21) | pass |
| jellyfin | 375 (2026-12-19) | 375 (2026-12-21) | pass |
| koel | 0 (2026-12-21) | 238 (2026-12-21) | pass |
| ktor | 0 (2026-12-21) | 25 (2026-12-21) | pass |
| kubernetes | 20 (2026-12-19) | 47 (2026-12-21) | pass |
| laravel | 0 (2026-12-19) | 0 (2026-12-21) | pass |
| mastodon | 4 (2026-12-21) | 778 (2026-12-21) | pass |
| microservices-demo | 1 (2026-12-21) | 1 (2026-12-21) | pass |
| nest | 422 (2026-12-21) | 419 (2026-12-21) | pass |
| okhttp | 0 (2026-12-19) | 0 (2026-12-21) | pass |
| preact | 0 (2026-12-19) | 0 (2026-12-21) | pass |
| prometheus | 58 (2026-12-19) | 58 (2026-12-21) | pass |
| pydantic | 0 (2026-12-21) | 0 (2026-12-21) | pass |
| redis | 0 (2026-12-19) | 0 (2026-12-21) | pass |
| ripgrep | 0 (2026-12-21) | 0 (2026-12-21) | pass |
| ruff | 0 (2026-12-19) | 0 (2026-12-21) | pass |
| scikit-learn | 0 (2026-12-19) | 0 (2026-12-21) | pass |
| sinatra | 0 (2026-12-21) | 1 (2026-12-21) | pass |
| spring-petclinic | 0 (2026-12-21) | 17 (2026-12-21) | pass |
| tokio | 0 (2026-12-19) | 0 (2026-12-21) | pass |
| vite | 0 (2026-12-21) | 0 (2026-12-21) | pass |
| vscode | 3 (2026-12-19) | 3 (2026-12-21) | pass |
| vue-core | 0 (2026-12-19) | 0 (2026-12-21) | pass |

## What a change deploys (`deploys`)

| day | gm | repos | edits listed right | same 9 repos | answer time |
|---|---|---|---|---|---|
| 2026-12-20 | `8bbbbe3` ~ | 9 | 15 of 15 | 15 of 15 | 0.99 s |
| 2026-12-21 | `033f864`, `615f388` | 41 | 41 of 41 | 15 of 15 | 0.51 s |

| repository | edits listed right: first | latest | check |
|---|---|---|---|
| axum | 0 of 0 (2026-12-21) | 0 of 0 (2026-12-21) | pass |
| caddy | 0 of 0 (2026-12-20) | 0 of 0 (2026-12-21) | pass |
| celery | 0 of 0 (2026-12-21) | 0 of 0 (2026-12-21) | pass |
| curl | 0 of 0 (2026-12-21) | 0 of 0 (2026-12-21) | pass |
| django | 0 of 0 (2026-12-20) | 0 of 0 (2026-12-21) | pass |
| docusaurus | 4 of 4 (2026-12-20) | 4 of 4 (2026-12-21) | pass |
| eshop | 4 of 4 (2026-12-21) | 4 of 4 (2026-12-21) | pass |
| excalidraw | 1 of 1 (2026-12-21) | 1 of 1 (2026-12-21) | pass |
| express | 0 of 0 (2026-12-21) | 0 of 0 (2026-12-21) | pass |
| fastapi | 0 of 0 (2026-12-21) | 0 of 0 (2026-12-21) | pass |
| flask | 0 of 0 (2026-12-21) | 0 of 0 (2026-12-21) | pass |
| gin | 0 of 0 (2026-12-21) | 0 of 0 (2026-12-21) | pass |
| gitea | 0 of 0 (2026-12-21) | 0 of 0 (2026-12-21) | pass |
| gson | 0 of 0 (2026-12-21) | 0 of 0 (2026-12-21) | pass |
| guava | 0 of 0 (2026-12-21) | 0 of 0 (2026-12-21) | pass |
| helix | 0 of 0 (2026-12-21) | 0 of 0 (2026-12-21) | pass |
| hono | 4 of 4 (2026-12-21) | 4 of 4 (2026-12-21) | pass |
| hugo | 0 of 0 (2026-12-21) | 0 of 0 (2026-12-21) | pass |
| jekyll | 0 of 0 (2026-12-21) | 0 of 0 (2026-12-21) | pass |
| jellyfin | 3 of 3 (2026-12-20) | 3 of 3 (2026-12-21) | pass |
| koel | 0 of 0 (2026-12-21) | 0 of 0 (2026-12-21) | pass |
| ktor | 0 of 0 (2026-12-21) | 0 of 0 (2026-12-21) | pass |
| kubernetes | 2 of 2 (2026-12-20) | 2 of 2 (2026-12-21) | pass |
| laravel | 1 of 1 (2026-12-20) | 1 of 1 (2026-12-21) | pass |
| mastodon | 1 of 1 (2026-12-21) | 1 of 1 (2026-12-21) | pass |
| microservices-demo | 4 of 4 (2026-12-21) | 4 of 4 (2026-12-21) | pass |
| nest | 4 of 4 (2026-12-21) | 4 of 4 (2026-12-21) | pass |
| okhttp | 0 of 0 (2026-12-20) | 0 of 0 (2026-12-21) | pass |
| preact | 1 of 1 (2026-12-21) | 1 of 1 (2026-12-21) | pass |
| prometheus | 2 of 2 (2026-12-20) | 2 of 2 (2026-12-21) | pass |
| pydantic | 0 of 0 (2026-12-21) | 0 of 0 (2026-12-21) | pass |
| redis | 0 of 0 (2026-12-21) | 0 of 0 (2026-12-21) | pass |
| ripgrep | 0 of 0 (2026-12-21) | 0 of 0 (2026-12-21) | pass |
| ruff | 1 of 1 (2026-12-21) | 1 of 1 (2026-12-21) | pass |
| scikit-learn | 0 of 0 (2026-12-21) | 0 of 0 (2026-12-21) | pass |
| sinatra | 0 of 0 (2026-12-21) | 0 of 0 (2026-12-21) | pass |
| spring-petclinic | 0 of 0 (2026-12-21) | 0 of 0 (2026-12-21) | pass |
| tokio | 0 of 0 (2026-12-21) | 0 of 0 (2026-12-21) | pass |
| vite | 4 of 4 (2026-12-21) | 4 of 4 (2026-12-21) | pass |
| vscode | 2 of 2 (2026-12-21) | 2 of 2 (2026-12-21) | pass |
| vue-core | 2 of 3 (2026-12-20) | 3 of 3 (2026-12-21) | pass |

## Effects outside the checkout (`effects`)

| day | gm | repos | flagged | same 17 repos | commands read | to review: unflagged that look lasting | to review: flagged that look local |
|---|---|---|---|---|---|---|---|
| 2026-12-19 | `9b8f018`, `658ff9a` ~ | 17 | 73 | 73 | 2466 | 4 | 0 |
| 2026-12-20 | `2103bf2` ~ | 17 | 73 | 73 | 2466 | 4 | 0 |
| 2026-12-21 | `033f864`, `615f388` | 41 | 159 | 73 | 5591 | 13 | 0 |

| repository | flagged: first | latest | check |
|---|---|---|---|
| axum | 0 (2026-12-21) | 0 (2026-12-21) | – |
| caddy | 1 (2026-12-19) | 2 (2026-12-21) | – |
| celery | 3 (2026-12-21) | 3 (2026-12-21) | – |
| curl | 1 (2026-12-21) | 1 (2026-12-21) | – |
| django | 1 (2026-12-19) | 3 (2026-12-21) | – |
| docusaurus | 1 (2026-12-19) | 1 (2026-12-21) | – |
| eshop | 1 (2026-12-21) | 1 (2026-12-21) | – |
| excalidraw | 3 (2026-12-21) | 3 (2026-12-21) | – |
| express | 2 (2026-12-21) | 2 (2026-12-21) | – |
| fastapi | 6 (2026-12-21) | 6 (2026-12-21) | – |
| flask | 1 (2026-12-21) | 1 (2026-12-21) | – |
| gin | 3 (2026-12-21) | 3 (2026-12-21) | – |
| gitea | 11 (2026-12-21) | 11 (2026-12-21) | – |
| gson | 0 (2026-12-19) | 1 (2026-12-21) | – |
| guava | 0 (2026-12-21) | 0 (2026-12-21) | – |
| helix | 1 (2026-12-21) | 1 (2026-12-21) | – |
| hono | 1 (2026-12-21) | 1 (2026-12-21) | – |
| hugo | 10 (2026-12-21) | 10 (2026-12-21) | – |
| jekyll | 0 (2026-12-19) | 1 (2026-12-21) | – |
| jellyfin | 0 (2026-12-19) | 1 (2026-12-21) | – |
| koel | 3 (2026-12-21) | 3 (2026-12-21) | – |
| ktor | 4 (2026-12-21) | 4 (2026-12-21) | – |
| kubernetes | 0 (2026-12-19) | 0 (2026-12-21) | – |
| laravel | 1 (2026-12-19) | 3 (2026-12-21) | – |
| mastodon | 2 (2026-12-21) | 2 (2026-12-21) | – |
| microservices-demo | 11 (2026-12-21) | 11 (2026-12-21) | – |
| nest | 5 (2026-12-21) | 5 (2026-12-21) | – |
| okhttp | 0 (2026-12-19) | 1 (2026-12-21) | – |
| preact | 0 (2026-12-19) | 0 (2026-12-21) | – |
| prometheus | 6 (2026-12-19) | 8 (2026-12-21) | – |
| pydantic | 7 (2026-12-21) | 7 (2026-12-21) | – |
| redis | 1 (2026-12-19) | 26 (2026-12-21) | – |
| ripgrep | 7 (2026-12-21) | 7 (2026-12-21) | – |
| ruff | 12 (2026-12-19) | 20 (2026-12-21) | – |
| scikit-learn | 0 (2026-12-19) | 0 (2026-12-21) | – |
| sinatra | 1 (2026-12-21) | 1 (2026-12-21) | – |
| spring-petclinic | 1 (2026-12-21) | 1 (2026-12-21) | – |
| tokio | 1 (2026-12-19) | 2 (2026-12-21) | – |
| vite | 2 (2026-12-21) | 2 (2026-12-21) | – |
| vscode | 1 (2026-12-19) | 4 (2026-12-21) | – |
| vue-core | 0 (2026-12-19) | 0 (2026-12-21) | – |

## Resources on demand (`resources`)

| day | gm | repos | commands needing Docker | same 17 repos | to review: possible misses | to review: possible false alarms | hook time |
|---|---|---|---|---|---|---|---|
| 2026-12-20 | `199c9f8`, `2103bf2` ~ | 17 | 17 | 17 | 0 | 0 | 9 ms |
| 2026-12-21 | `033f864`, `615f388` | 41 | 61 | 17 | 7 | 2 | 9 ms |

| repository | commands needing Docker: first | latest | check |
|---|---|---|---|
| axum | 0 (2026-12-21) | 0 (2026-12-21) | – |
| caddy | 0 (2026-12-20) | 0 (2026-12-21) | – |
| celery | 15 (2026-12-21) | 15 (2026-12-21) | – |
| curl | 0 (2026-12-21) | 0 (2026-12-21) | – |
| django | 0 (2026-12-20) | 0 (2026-12-21) | – |
| docusaurus | 0 (2026-12-20) | 0 (2026-12-21) | – |
| eshop | 0 (2026-12-21) | 0 (2026-12-21) | – |
| excalidraw | 1 (2026-12-21) | 1 (2026-12-21) | – |
| express | 0 (2026-12-21) | 0 (2026-12-21) | – |
| fastapi | 0 (2026-12-21) | 0 (2026-12-21) | – |
| flask | 0 (2026-12-21) | 0 (2026-12-21) | – |
| gin | 0 (2026-12-21) | 0 (2026-12-21) | – |
| gitea | 4 (2026-12-21) | 4 (2026-12-21) | – |
| gson | 0 (2026-12-20) | 0 (2026-12-21) | – |
| guava | 0 (2026-12-21) | 0 (2026-12-21) | – |
| helix | 0 (2026-12-21) | 0 (2026-12-21) | – |
| hono | 0 (2026-12-21) | 0 (2026-12-21) | – |
| hugo | 0 (2026-12-21) | 0 (2026-12-21) | – |
| jekyll | 0 (2026-12-20) | 0 (2026-12-21) | – |
| jellyfin | 1 (2026-12-20) | 1 (2026-12-21) | – |
| koel | 2 (2026-12-21) | 2 (2026-12-21) | – |
| ktor | 0 (2026-12-21) | 0 (2026-12-21) | – |
| kubernetes | 0 (2026-12-20) | 0 (2026-12-21) | – |
| laravel | 3 (2026-12-20) | 4 (2026-12-21) | – |
| mastodon | 5 (2026-12-21) | 5 (2026-12-21) | – |
| microservices-demo | 4 (2026-12-21) | 4 (2026-12-21) | – |
| nest | 0 (2026-12-21) | 0 (2026-12-21) | – |
| okhttp | 0 (2026-12-20) | 0 (2026-12-21) | – |
| preact | 0 (2026-12-20) | 0 (2026-12-21) | – |
| prometheus | 7 (2026-12-20) | 7 (2026-12-21) | – |
| pydantic | 0 (2026-12-21) | 0 (2026-12-21) | – |
| redis | 0 (2026-12-20) | 0 (2026-12-21) | – |
| ripgrep | 7 (2026-12-21) | 7 (2026-12-21) | – |
| ruff | 5 (2026-12-20) | 5 (2026-12-21) | – |
| scikit-learn | 0 (2026-12-20) | 0 (2026-12-21) | – |
| sinatra | 0 (2026-12-21) | 0 (2026-12-21) | – |
| spring-petclinic | 6 (2026-12-21) | 6 (2026-12-21) | – |
| tokio | 0 (2026-12-20) | 0 (2026-12-21) | – |
| vite | 0 (2026-12-21) | 0 (2026-12-21) | – |
| vscode | 0 (2026-12-20) | 0 (2026-12-21) | – |
| vue-core | 0 (2026-12-20) | 0 (2026-12-21) | – |

## The repository's own checks (`own_checks`)

| day | gm | repos | checks found | same 17 repos | drafts parsed | parse errors |
|---|---|---|---|---|---|---|
| 2026-12-20 | `5db7b25` ~ | 17 | 22 | 22 | 22 | 0 |
| 2026-12-21 | `033f864`, `615f388` | 41 | 61 | 22 | 61 | 0 |

| repository | checks found: first | latest | check |
|---|---|---|---|
| axum | 1 (2026-12-21) | 1 (2026-12-21) | pass |
| caddy | 2 (2026-12-20) | 2 (2026-12-21) | pass |
| celery | 3 (2026-12-21) | 3 (2026-12-21) | pass |
| curl | 0 (2026-12-21) | 0 (2026-12-21) | pass |
| django | 3 (2026-12-20) | 3 (2026-12-21) | pass |
| docusaurus | 1 (2026-12-20) | 1 (2026-12-21) | pass |
| eshop | 0 (2026-12-21) | 0 (2026-12-21) | pass |
| excalidraw | 0 (2026-12-21) | 0 (2026-12-21) | pass |
| express | 1 (2026-12-21) | 1 (2026-12-21) | pass |
| fastapi | 4 (2026-12-21) | 4 (2026-12-21) | pass |
| flask | 4 (2026-12-21) | 4 (2026-12-21) | pass |
| gin | 2 (2026-12-21) | 2 (2026-12-21) | pass |
| gitea | 4 (2026-12-21) | 4 (2026-12-21) | pass |
| gson | 0 (2026-12-20) | 0 (2026-12-21) | pass |
| guava | 0 (2026-12-21) | 0 (2026-12-21) | pass |
| helix | 1 (2026-12-21) | 1 (2026-12-21) | pass |
| hono | 2 (2026-12-21) | 2 (2026-12-21) | pass |
| hugo | 1 (2026-12-21) | 1 (2026-12-21) | pass |
| jekyll | 0 (2026-12-20) | 0 (2026-12-21) | pass |
| jellyfin | 0 (2026-12-20) | 0 (2026-12-21) | pass |
| koel | 2 (2026-12-21) | 2 (2026-12-21) | pass |
| ktor | 0 (2026-12-21) | 0 (2026-12-21) | pass |
| kubernetes | 1 (2026-12-20) | 1 (2026-12-21) | pass |
| laravel | 0 (2026-12-20) | 0 (2026-12-21) | pass |
| mastodon | 4 (2026-12-21) | 4 (2026-12-21) | pass |
| microservices-demo | 0 (2026-12-21) | 0 (2026-12-21) | pass |
| nest | 1 (2026-12-21) | 1 (2026-12-21) | pass |
| okhttp | 0 (2026-12-20) | 0 (2026-12-21) | pass |
| preact | 2 (2026-12-20) | 2 (2026-12-21) | pass |
| prometheus | 2 (2026-12-20) | 2 (2026-12-21) | pass |
| pydantic | 6 (2026-12-21) | 6 (2026-12-21) | pass |
| redis | 0 (2026-12-20) | 0 (2026-12-21) | pass |
| ripgrep | 1 (2026-12-21) | 1 (2026-12-21) | pass |
| ruff | 5 (2026-12-20) | 5 (2026-12-21) | pass |
| scikit-learn | 1 (2026-12-20) | 1 (2026-12-21) | pass |
| sinatra | 0 (2026-12-21) | 0 (2026-12-21) | pass |
| spring-petclinic | 0 (2026-12-21) | 0 (2026-12-21) | pass |
| tokio | 1 (2026-12-20) | 1 (2026-12-21) | pass |
| vite | 2 (2026-12-21) | 2 (2026-12-21) | pass |
| vscode | 0 (2026-12-20) | 0 (2026-12-21) | pass |
| vue-core | 4 (2026-12-20) | 4 (2026-12-21) | pass |

## Setup that has stopped working (`setup`)

| day | gm | repos | planted faults reported | found in the repositories themselves | wrong |
|---|---|---|---|---|---|
| 2026-12-22 | `e29c2e1` | 41 | 123 of 123 | 13 | 0 |

| repository | planted faults reported: first | latest | check |
|---|---|---|---|
| axum | 3 of 3 (2026-12-22) | 3 of 3 (2026-12-22) | pass |
| caddy | 3 of 3 (2026-12-22) | 3 of 3 (2026-12-22) | pass |
| celery | 3 of 3 (2026-12-22) | 3 of 3 (2026-12-22) | pass |
| curl | 3 of 3 (2026-12-22) | 3 of 3 (2026-12-22) | pass |
| django | 3 of 3 (2026-12-22) | 3 of 3 (2026-12-22) | pass |
| docusaurus | 3 of 3 (2026-12-22) | 3 of 3 (2026-12-22) | pass |
| eshop | 3 of 3 (2026-12-22) | 3 of 3 (2026-12-22) | pass |
| excalidraw | 3 of 3 (2026-12-22) | 3 of 3 (2026-12-22) | pass |
| express | 3 of 3 (2026-12-22) | 3 of 3 (2026-12-22) | pass |
| fastapi | 3 of 3 (2026-12-22) | 3 of 3 (2026-12-22) | pass |
| flask | 3 of 3 (2026-12-22) | 3 of 3 (2026-12-22) | pass |
| gin | 3 of 3 (2026-12-22) | 3 of 3 (2026-12-22) | pass |
| gitea | 3 of 3 (2026-12-22) | 3 of 3 (2026-12-22) | pass |
| gson | 3 of 3 (2026-12-22) | 3 of 3 (2026-12-22) | pass |
| guava | 3 of 3 (2026-12-22) | 3 of 3 (2026-12-22) | pass |
| helix | 3 of 3 (2026-12-22) | 3 of 3 (2026-12-22) | pass |
| hono | 3 of 3 (2026-12-22) | 3 of 3 (2026-12-22) | pass |
| hugo | 3 of 3 (2026-12-22) | 3 of 3 (2026-12-22) | pass |
| jekyll | 3 of 3 (2026-12-22) | 3 of 3 (2026-12-22) | pass |
| jellyfin | 3 of 3 (2026-12-22) | 3 of 3 (2026-12-22) | pass |
| koel | 3 of 3 (2026-12-22) | 3 of 3 (2026-12-22) | pass |
| ktor | 3 of 3 (2026-12-22) | 3 of 3 (2026-12-22) | pass |
| kubernetes | 3 of 3 (2026-12-22) | 3 of 3 (2026-12-22) | pass |
| laravel | 3 of 3 (2026-12-22) | 3 of 3 (2026-12-22) | pass |
| mastodon | 3 of 3 (2026-12-22) | 3 of 3 (2026-12-22) | pass |
| microservices-demo | 3 of 3 (2026-12-22) | 3 of 3 (2026-12-22) | pass |
| nest | 3 of 3 (2026-12-22) | 3 of 3 (2026-12-22) | pass |
| okhttp | 3 of 3 (2026-12-22) | 3 of 3 (2026-12-22) | pass |
| preact | 3 of 3 (2026-12-22) | 3 of 3 (2026-12-22) | pass |
| prometheus | 3 of 3 (2026-12-22) | 3 of 3 (2026-12-22) | pass |
| pydantic | 3 of 3 (2026-12-22) | 3 of 3 (2026-12-22) | pass |
| redis | 3 of 3 (2026-12-22) | 3 of 3 (2026-12-22) | pass |
| ripgrep | 3 of 3 (2026-12-22) | 3 of 3 (2026-12-22) | pass |
| ruff | 3 of 3 (2026-12-22) | 3 of 3 (2026-12-22) | pass |
| scikit-learn | 3 of 3 (2026-12-22) | 3 of 3 (2026-12-22) | pass |
| sinatra | 3 of 3 (2026-12-22) | 3 of 3 (2026-12-22) | pass |
| spring-petclinic | 3 of 3 (2026-12-22) | 3 of 3 (2026-12-22) | pass |
| tokio | 3 of 3 (2026-12-22) | 3 of 3 (2026-12-22) | pass |
| vite | 3 of 3 (2026-12-22) | 3 of 3 (2026-12-22) | pass |
| vscode | 3 of 3 (2026-12-22) | 3 of 3 (2026-12-22) | pass |
| vue-core | 3 of 3 (2026-12-22) | 3 of 3 (2026-12-22) | pass |

## Rules switched on in old code (`rules`)

| day | gm | repos | old violations recorded | files counted differently from a scan | steps right (one more, one fewer, a typo, …) | whole tree, median |
|---|---|---|---|---|---|---|
| 2026-12-22 | `dev`, `92020c3` | 41 | 13,584 | 0 | 272 of 272 | 307.3 ms |

| repository | old violations recorded: first | latest | check |
|---|---|---|---|
| axum | 6 (2026-12-22) | 6 (2026-12-22) | pass |
| caddy | 85 (2026-12-22) | 85 (2026-12-22) | pass |
| celery | 24 (2026-12-22) | 31 (2026-12-22) | pass |
| curl | 42 (2026-12-22) | 42 (2026-12-22) | pass |
| django | 37 (2026-12-22) | 37 (2026-12-22) | pass |
| docusaurus | 307 (2026-12-22) | 309 (2026-12-22) | pass |
| eshop | 7 (2026-12-22) | 7 (2026-12-22) | pass |
| excalidraw | 111 (2026-12-22) | 111 (2026-12-22) | pass |
| express | 0 (2026-12-22) | 0 (2026-12-22) | pass |
| fastapi | 26 (2026-12-22) | 26 (2026-12-22) | pass |
| flask | 0 (2026-12-22) | 0 (2026-12-22) | pass |
| gin | 5 (2026-12-22) | 5 (2026-12-22) | pass |
| gitea | 653 (2026-12-22) | 653 (2026-12-22) | pass |
| gson | 26 (2026-12-22) | 26 (2026-12-22) | pass |
| guava | 1,669 (2026-12-22) | 1,669 (2026-12-22) | pass |
| helix | 280 (2026-12-22) | 280 (2026-12-22) | pass |
| hono | 0 (2026-12-22) | 0 (2026-12-22) | pass |
| hugo | 102 (2026-12-22) | 102 (2026-12-22) | pass |
| jekyll | 14 (2026-12-22) | 14 (2026-12-22) | pass |
| jellyfin | 148 (2026-12-22) | 148 (2026-12-22) | pass |
| koel | 1 (2026-12-22) | 1 (2026-12-22) | pass |
| ktor | 114 (2026-12-22) | 114 (2026-12-22) | pass |
| kubernetes | 6,224 (2026-12-22) | 6,224 (2026-12-22) | pass |
| laravel | 0 (2026-12-22) | 0 (2026-12-22) | pass |
| mastodon | 90 (2026-12-22) | 90 (2026-12-22) | pass |
| microservices-demo | 25 (2026-12-22) | 25 (2026-12-22) | pass |
| nest | 6 (2026-12-22) | 6 (2026-12-22) | pass |
| okhttp | 211 (2026-12-22) | 211 (2026-12-22) | pass |
| preact | 33 (2026-12-22) | 33 (2026-12-22) | pass |
| prometheus | 256 (2026-12-22) | 256 (2026-12-22) | pass |
| pydantic | 117 (2026-12-22) | 117 (2026-12-22) | pass |
| redis | 82 (2026-12-22) | 97 (2026-12-22) | pass |
| ripgrep | 9 (2026-12-22) | 9 (2026-12-22) | pass |
| ruff | 904 (2026-12-22) | 904 (2026-12-22) | pass |
| scikit-learn | 369 (2026-12-22) | 369 (2026-12-22) | pass |
| sinatra | 2 (2026-12-22) | 2 (2026-12-22) | pass |
| spring-petclinic | 0 (2026-12-22) | 0 (2026-12-22) | pass |
| tokio | 64 (2026-12-22) | 64 (2026-12-22) | pass |
| vite | 37 (2026-12-22) | 37 (2026-12-22) | pass |
| vscode | 1,450 (2026-12-22) | 1,450 (2026-12-22) | pass |
| vue-core | 24 (2026-12-22) | 24 (2026-12-22) | pass |

## Rules about the shape of code (`code`)

| day | gm | repos | findings | `ast-grep scan`'s | differ | whole tree without the rules, median | with 13 rules, median | `ast-grep scan`, median |
|---|---|---|---|---|---|---|---|---|
| 2026-12-22 | `74636db`, `92020c3` ~ | 41 | 45,349 | 45,353 | 4 | 26.9 ms | 188.9 ms | 337.01 ms |

| repository | findings: first | latest | check |
|---|---|---|---|
| axum | 264 (2026-12-22) | 264 (2026-12-22) | pass |
| caddy | 11 (2026-12-22) | 11 (2026-12-22) | pass |
| celery | 8,316 (2026-12-22) | 8,316 (2026-12-22) | pass |
| curl | 571 (2026-12-22) | 571 (2026-12-22) | pass |
| django | 98 (2026-12-22) | 98 (2026-12-22) | pass |
| docusaurus | 38 (2026-12-22) | 38 (2026-12-22) | pass |
| eshop | 37 (2026-12-22) | 37 (2026-12-22) | pass |
| excalidraw | 184 (2026-12-22) | 184 (2026-12-22) | pass |
| express | 41 (2026-12-22) | 41 (2026-12-22) | pass |
| fastapi | 7,420 (2026-12-22) | 7,420 (2026-12-22) | pass |
| flask | 1,062 (2026-12-22) | 1,062 (2026-12-22) | pass |
| gin | 5 (2026-12-22) | 5 (2026-12-22) | pass |
| gitea | 60 (2026-12-22) | 60 (2026-12-22) | pass |
| gson | 3 (2026-12-22) | 3 (2026-12-22) | pass |
| guava | 10 (2026-12-22) | 10 (2026-12-22) | pass |
| helix | 304 (2026-12-22) | 304 (2026-12-22) | pass |
| hono | 154 (2026-12-22) | 154 (2026-12-22) | pass |
| hugo | 26 (2026-12-22) | 26 (2026-12-22) | pass |
| jekyll | 24 (2026-12-22) | 24 (2026-12-22) | pass |
| jellyfin | 338 (2026-12-22) | 338 (2026-12-22) | pass |
| koel | 15 (2026-12-22) | 15 (2026-12-22) | pass |
| ktor | 60 (2026-12-22) | 60 (2026-12-22) | fail |
| kubernetes | 1,094 (2026-12-22) | 1,094 (2026-12-22) | pass |
| laravel | 0 (2026-12-22) | 0 (2026-12-22) | pass |
| mastodon | 13 (2026-12-22) | 13 (2026-12-22) | pass |
| microservices-demo | 15 (2026-12-22) | 15 (2026-12-22) | pass |
| nest | 2,052 (2026-12-22) | 2,052 (2026-12-22) | pass |
| okhttp | 192 (2026-12-22) | 192 (2026-12-22) | pass |
| preact | 58 (2026-12-22) | 58 (2026-12-22) | pass |
| prometheus | 79 (2026-12-22) | 79 (2026-12-22) | pass |
| pydantic | 10,940 (2026-12-22) | 10,940 (2026-12-22) | pass |
| redis | 332 (2026-12-22) | 332 (2026-12-22) | pass |
| ripgrep | 729 (2026-12-22) | 729 (2026-12-22) | pass |
| ruff | 924 (2026-12-22) | 924 (2026-12-22) | pass |
| scikit-learn | 6,047 (2026-12-22) | 6,047 (2026-12-22) | pass |
| sinatra | 8 (2026-12-22) | 8 (2026-12-22) | pass |
| spring-petclinic | 5 (2026-12-22) | 5 (2026-12-22) | pass |
| tokio | 1,497 (2026-12-22) | 1,497 (2026-12-22) | pass |
| vite | 278 (2026-12-22) | 278 (2026-12-22) | pass |
| vscode | 1,525 (2026-12-22) | 1,525 (2026-12-22) | pass |
| vue-core | 520 (2026-12-22) | 520 (2026-12-22) | pass |

## Lessons from incidents (`incidents`)

| day | gm | repos | write-ups handled right | shown once on opening the file | time to import, median |
|---|---|---|---|---|---|
| 2026-12-22 | `52cf1e6`, `92020c3` ~ | 41 | 164 of 164 | 123 of 123 | 568.69 ms |

| repository | write-ups handled right: first | latest | check |
|---|---|---|---|
| axum | 4 of 4 (2026-12-22) | 4 of 4 (2026-12-22) | pass |
| caddy | 4 of 4 (2026-12-22) | 4 of 4 (2026-12-22) | pass |
| celery | 4 of 4 (2026-12-22) | 4 of 4 (2026-12-22) | pass |
| curl | 4 of 4 (2026-12-22) | 4 of 4 (2026-12-22) | pass |
| django | 4 of 4 (2026-12-22) | 4 of 4 (2026-12-22) | pass |
| docusaurus | 4 of 4 (2026-12-22) | 4 of 4 (2026-12-22) | pass |
| eshop | 4 of 4 (2026-12-22) | 4 of 4 (2026-12-22) | pass |
| excalidraw | 4 of 4 (2026-12-22) | 4 of 4 (2026-12-22) | pass |
| express | 3 of 4 (2026-12-22) | 4 of 4 (2026-12-22) | pass |
| fastapi | 4 of 4 (2026-12-22) | 4 of 4 (2026-12-22) | pass |
| flask | 4 of 4 (2026-12-22) | 4 of 4 (2026-12-22) | pass |
| gin | 4 of 4 (2026-12-22) | 4 of 4 (2026-12-22) | pass |
| gitea | 4 of 4 (2026-12-22) | 4 of 4 (2026-12-22) | pass |
| gson | 4 of 4 (2026-12-22) | 4 of 4 (2026-12-22) | pass |
| guava | 4 of 4 (2026-12-22) | 4 of 4 (2026-12-22) | pass |
| helix | 4 of 4 (2026-12-22) | 4 of 4 (2026-12-22) | pass |
| hono | 4 of 4 (2026-12-22) | 4 of 4 (2026-12-22) | pass |
| hugo | 4 of 4 (2026-12-22) | 4 of 4 (2026-12-22) | pass |
| jekyll | 4 of 4 (2026-12-22) | 4 of 4 (2026-12-22) | pass |
| jellyfin | 4 of 4 (2026-12-22) | 4 of 4 (2026-12-22) | pass |
| koel | 4 of 4 (2026-12-22) | 4 of 4 (2026-12-22) | pass |
| ktor | 4 of 4 (2026-12-22) | 4 of 4 (2026-12-22) | pass |
| kubernetes | 4 of 4 (2026-12-22) | 4 of 4 (2026-12-22) | pass |
| laravel | 4 of 4 (2026-12-22) | 4 of 4 (2026-12-22) | pass |
| mastodon | 4 of 4 (2026-12-22) | 4 of 4 (2026-12-22) | pass |
| microservices-demo | 4 of 4 (2026-12-22) | 4 of 4 (2026-12-22) | pass |
| nest | 4 of 4 (2026-12-22) | 4 of 4 (2026-12-22) | pass |
| okhttp | 4 of 4 (2026-12-22) | 4 of 4 (2026-12-22) | pass |
| preact | 4 of 4 (2026-12-22) | 4 of 4 (2026-12-22) | pass |
| prometheus | 4 of 4 (2026-12-22) | 4 of 4 (2026-12-22) | pass |
| pydantic | 4 of 4 (2026-12-22) | 4 of 4 (2026-12-22) | pass |
| redis | 4 of 4 (2026-12-22) | 4 of 4 (2026-12-22) | pass |
| ripgrep | 4 of 4 (2026-12-22) | 4 of 4 (2026-12-22) | pass |
| ruff | 4 of 4 (2026-12-22) | 4 of 4 (2026-12-22) | pass |
| scikit-learn | 4 of 4 (2026-12-22) | 4 of 4 (2026-12-22) | pass |
| sinatra | 4 of 4 (2026-12-22) | 4 of 4 (2026-12-22) | pass |
| spring-petclinic | 4 of 4 (2026-12-22) | 4 of 4 (2026-12-22) | pass |
| tokio | 4 of 4 (2026-12-22) | 4 of 4 (2026-12-22) | pass |
| vite | 4 of 4 (2026-12-22) | 4 of 4 (2026-12-22) | pass |
| vscode | 4 of 4 (2026-12-22) | 4 of 4 (2026-12-22) | pass |
| vue-core | 4 of 4 (2026-12-22) | 4 of 4 (2026-12-22) | pass |

## Gaps in CI (`ci`)

| day | gm | repos | workflows read | findings, all read by hand | planted gaps found | other findings from planting | time to answer, median |
|---|---|---|---|---|---|---|---|
| 2026-12-22 | `dev`, `92020c3` | 40 | 367 | 8 (0 false) | 160 of 160 | 0 | 131.13 ms |

| repository | workflows read: first | latest | check |
|---|---|---|---|
| axum | 2 (2026-12-22) | 2 (2026-12-22) | pass |
| caddy | 8 (2026-12-22) | 8 (2026-12-22) | pass |
| celery | 8 (2026-12-22) | 8 (2026-12-22) | pass |
| curl | 16 (2026-12-22) | 16 (2026-12-22) | pass |
| django | 18 (2026-12-22) | 18 (2026-12-22) | pass |
| docusaurus | 15 (2026-12-22) | 15 (2026-12-22) | pass |
| eshop | 5 (2026-12-22) | 5 (2026-12-22) | pass |
| excalidraw | 12 (2026-12-22) | 12 (2026-12-22) | pass |
| express | 5 (2026-12-22) | 5 (2026-12-22) | pass |
| fastapi | 17 (2026-12-22) | 17 (2026-12-22) | pass |
| flask | 5 (2026-12-22) | 5 (2026-12-22) | pass |
| gin | 4 (2026-12-22) | 4 (2026-12-22) | pass |
| gitea | 18 (2026-12-22) | 18 (2026-12-22) | pass |
| gson | 6 (2026-12-22) | 6 (2026-12-22) | pass |
| guava | 2 (2026-12-22) | 2 (2026-12-22) | pass |
| helix | 4 (2026-12-22) | 4 (2026-12-22) | pass |
| hono | 7 (2026-12-22) | 7 (2026-12-22) | pass |
| hugo | 3 (2026-12-22) | 3 (2026-12-22) | pass |
| jekyll | 8 (2026-12-22) | 8 (2026-12-22) | pass |
| jellyfin | 14 (2026-12-22) | 14 (2026-12-22) | pass |
| koel | 8 (2026-12-22) | 8 (2026-12-22) | pass |
| ktor | 10 (2026-12-22) | 10 (2026-12-22) | pass |
| laravel | 14 (2026-12-22) | 14 (2026-12-22) | pass |
| mastodon | 19 (2026-12-22) | 19 (2026-12-22) | pass |
| microservices-demo | 10 (2026-12-22) | 10 (2026-12-22) | pass |
| nest | 4 (2026-12-22) | 4 (2026-12-22) | pass |
| okhttp | 3 (2026-12-22) | 3 (2026-12-22) | pass |
| preact | 8 (2026-12-22) | 8 (2026-12-22) | pass |
| prometheus | 12 (2026-12-22) | 12 (2026-12-22) | pass |
| pydantic | 10 (2026-12-22) | 10 (2026-12-22) | pass |
| redis | 10 (2026-12-22) | 10 (2026-12-22) | pass |
| ripgrep | 3 (2026-12-22) | 3 (2026-12-22) | pass |
| ruff | 13 (2026-12-22) | 13 (2026-12-22) | pass |
| scikit-learn | 12 (2026-12-22) | 12 (2026-12-22) | pass |
| sinatra | 2 (2026-12-22) | 2 (2026-12-22) | pass |
| spring-petclinic | 3 (2026-12-22) | 3 (2026-12-22) | pass |
| tokio | 6 (2026-12-22) | 6 (2026-12-22) | pass |
| vite | 13 (2026-12-22) | 13 (2026-12-22) | pass |
| vscode | 19 (2026-12-22) | 19 (2026-12-22) | pass |
| vue-core | 11 (2026-12-22) | 11 (2026-12-22) | pass |

## Changes a merge would drop (`dropped`)

| day | gm | repos | merged branches judged | asked about | wrong or missed files | time to answer, median |
|---|---|---|---|---|---|---|
| 2026-12-22 | `dev`, `92020c3` | 5 | 3451 | 5 (0.1%) | 0 | 289.72 ms |

| repository | merged branches judged: first | latest | check |
|---|---|---|---|
| jellyfin | 120 (2026-12-22) | 700 (2026-12-22) | pass |
| nest | 700 (2026-12-22) | 700 (2026-12-22) | pass |
| okhttp | 120 (2026-12-22) | 700 (2026-12-22) | pass |
| prometheus | 120 (2026-12-22) | 700 (2026-12-22) | pass |
| sinatra | 120 (2026-12-22) | 651 (2026-12-22) | pass |


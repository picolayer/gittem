---
type: added
scope: code
---
`gm explore`, the `explore` tool and `/api/code/explore` say when nothing stands out: the answer starts with "low confidence", says why, and suggests what to try instead, so an agent rephrases rather than trusting a guess. The API returns it as `confidence: { level, why }`.

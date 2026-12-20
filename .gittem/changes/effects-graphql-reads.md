---
type: fixed
scope: effects
---
`gh api graphql` with a query is no longer recorded as a change to GitHub. gh sends every GraphQL request as a POST, so reads were listed as "changed GitHub: POST `graphql`" and the stop hook asked to undo them. A mutation is recorded by name: "changed GitHub: GraphQL mutation `addStar`".

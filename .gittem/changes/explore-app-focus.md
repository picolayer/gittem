---
type: changed
scope: code
---
When the first file clearly answers a question, `gm explore` and the `explore` tool keep the list in its app: files of other apps and packages that neither use it nor are used by it move down. Apps are the folders of package manifests (`package.json`, `pyproject.toml`, `Cargo.toml`, `go.mod`, `.csproj`, a `.sln` for the projects below it); `apps` under `[explore]` in `gittem.toml` names them when that doesn't fit.

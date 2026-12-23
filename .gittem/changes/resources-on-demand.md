---
type: added
scope: resources
---
Resources on demand: gittem starts the container engine (Docker Desktop, OrbStack, Colima, Rancher Desktop, or Podman's machine) when an agent's command needs it, such as `docker`, `docker compose` or `kind`, and stops it when no session has used it for 15 minutes. It stops only an engine it started itself, and leaves it on while anything an agent didn't start runs in it. When the engine is still starting, the agent's command is refused with `gm resources need docker`, which waits until it's ready. A session that comes back gets the engine started again. `gm resources`, the `resources` MCP tool and the new Resources page show each resource, who started it and which sessions use it, and start or stop it by hand. `~/.config/gittem/gittem.toml` sets the idle time, `manage = "auto" | "always" | "never"`, and adds resources of your own.

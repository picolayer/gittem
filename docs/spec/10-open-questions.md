# gittem spec — Open questions

Part of the [gittem spec](../VISION.md) · Draft v0.4

## 16. Open questions

1. **Name of the unit of work.** "Intent" is a working name. Alternatives: "Work", "Track", "Thread".
2. **Tree schema versioning.** How many parser versions do we serve concurrently, and how do we get tool maintainers (Astral, oxc, rust-analyzer) on board with a "cloud mode"?
3. **Affected-test precision.** Static graph only, or also runtime per-test coverage maps?
4. **Data masking for previews.** Do we build our own rules engine or integrate existing tools (e.g., Neon or partner anonymization)?
5. **Mobile partner choice.** Which partner do we use first, and can we white-label it so the experience feels native?
6. **Agent runtime isolation in self-hosted mode** where KVM isn't available.
7. **Ref consistency.** Raft per repo shard, or a Postgres-backed ref store?
8. **ADE partnerships.** Do we approach T3 Code and Orca to adopt the ADE backend API directly, or ship adapters ourselves first?
9. **Context plugin sandboxing.** Plugins run code on every prompt and file open. How do we isolate them and enforce latency and token budgets?
10. **Compute provider costs.** When teams bring their own provider accounts, how does gittem show cost per intent and per agent across providers?
11. **Rex extension points.** Which ones are public (third-party block types, client actions, pairing), and would the Rex team co-design the integration?
12. **Session migration depth.** Moving the workspace and transcript is straightforward. Resuming an agent's in-flight state depends on each agent (Claude Code, Codex and others) supporting resume or handoff. How far can we go per agent?
13. **Running jobs on team devices.** How do we isolate jobs on personal machines across macOS, Linux and Windows, and what's the trust model for peer-to-peer cache sharing between coworkers?
14. **Agent-to-agent protocol.** Do we design our own channel or build on an emerging standard (e.g., A2A)? How do agents from different vendors negotiate?
15. **Observability data handling.** How much production data do agents see, how is PII redacted, and is data pulled on demand or ingested?
16. **Prompt-injection defenses.** How strict should the untrusted-content model be in practice? How do we test it, for example with red-team suites run in CI against our own agent integrations?
17. **Security tool defaults.** Which Semgrep rulesets ship by default, and how do we keep default noise low enough that teams don't turn scanning off?
18. **Environment foundation.** Do we build on containers only, or also support Nix for exact reproducibility? How do we keep both from becoming two systems?
19. **macOS performance.** How do we make container-based dev services and builds fast enough on Macs that developers prefer `gm up` to native installs?
20. **CI import fidelity.** How much of the GitHub Actions marketplace (third-party actions) can we run or translate, and what is the fallback for the rest?
21. **Mobile app stack.** Native Swift and Kotlin, or a shared Rust core (via UniFFI) with native UI, or React Native?
22. **Async runtime and plugin ABI.** Confirm tokio plus wasmtime (WASI components) for plugins, and decide how stable the plugin ABI must be before 1.0.
23. **A shared prompt cache for a team.** Model providers charge less for a prompt that starts exactly like a recent one, so a team whose agents share a long, identical start (same commit, tools and rules, with personal details and local changes after it) would pay for it once. That needs one account and one gateway for every agent, and gittem promises not to sit between an agent and its model ([§11.4](07-integrations.md#114-ades-what-people-like-and-what-gittem-should-do-about-it-f4)). Should there be an optional gateway? Without one, gittem can still keep what its hooks add stable and late in the prompt, and measure how much of each session came from the cache.
24. **An open network of hubs.** After stage 3, on top of the [private network](15-private-network.md), could hubs of different owners find each other and share public projects, so open source can leave a central host without losing its contributors? What would they have to agree on: identity, moderation, discovery?
25. **How to say what gittem replaces.** The goal is a platform that can take over from today's git hosts at stage 3. The website describes gittem's own value and doesn't frame it around other products ([rules](../ux/site-personas.md#rules-for-the-page)). Does it say so openly, or only show it as stage 3?
26. **Who runs the relay?** Some pairs of networks can't connect directly ([§21.2](15-private-network.md#212-the-layers)). A public relay can't read the traffic but sees which keys talk. Is there a default one, or is it off until a person picks or runs their own?
27. **Who may revoke whom?** On a team with no central account: any member, the one who invited, or people the team names? What happens when two members revoke each other?
28. **How a person gets their key back** after losing every machine, without a central account and without a phrase nobody keeps.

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

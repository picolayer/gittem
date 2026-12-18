# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html). Commits after 0.1.0 follow [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/).

Changes waiting for the next release are entries in [`.gittem/changes/`](.gittem/changes/) (`gm changelog pending` lists them); `gm changelog release` moves them here. See [CONTRIBUTING.md](CONTRIBUTING.md#releases).

## [Unreleased]

## [0.1.0] - 2026-12-16

The first public release, a proof of concept, under the MIT license.

### Added

- **Hub** (`gm hub`): indexes your repositories, watches every worktree and pull request in flight, and serves the web GUI, the HTTP API and the MCP server. It runs on machines you own, next to GitHub.
- **Nodes** (`gm node`): your laptop, always-on machines and cloud containers as one pool that runs jobs.
- **In flight:** every worktree with the agent that made it; a mirror of GitHub pull requests, issues and project boards; merge conflicts predicted between in-flight work; watches that wake a person or an agent when a pull request merges, CI fails or a conflict appears (`gm wait`); and jobs on your machines or in GitHub Actions, including only the affected tests (`gm test --affected`).
- **Team** (`gm team`, `gm inbox`): teammates' hubs pair with an invite and see each other's work, with a shared board of claims, messages that wake agents, path leases, and a shared build and index cache (`gm cache`).
- **Codebase:** symbols, references, blast radius and the dependency graph (`gm index`); the services and which calls which; dependencies with licenses, vulnerabilities, outdated packages and SBOMs (`gm deps`, `gm sbom`); and the design system with its components, tokens, drift and live previews (`gm design`).
- **Health:** the quality of CLAUDE.md, AGENTS.md and other agent instructions; enforced rules in `.gittem/checks.yaml`, checked by `gm check`; dead code; and comments that need attention (TODOs, placeholders, commented-out code, suppressions).
- **For agents:** an MCP server (`gm mcp`) that reads code by symbol and syntax tree (`read_symbol`, `find_references`, `ast_search`, `repo_map`), checks a change (`check_changes`), waits for events (`wait_for`) and talks to the team (`send_message`, `board`), and `gm init` and `gm onboard` to set a project up.
- **Desktop app:** the GUI in its own window.
- **Website** ([gittem.com](https://gittem.com)): a landing page built around who visits it and what gittem gives them, in gittem's design language (DESIGN.md).

[Unreleased]: https://github.com/picolayer/gittem/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/picolayer/gittem/releases/tag/v0.1.0

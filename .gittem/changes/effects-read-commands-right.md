---
type: fixed
scope: effects
---
Side effects read commands the way a shell does: a trailing `# comment` is no longer taken for more packages (`uv tool install ruff@latest  # Install Ruff` was five installs), and `gh pr merge --squash 42` and `gh workflow run --ref main ci.yml` name the pull request and workflow instead of the first option.

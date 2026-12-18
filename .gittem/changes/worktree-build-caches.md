---
type: added
scope: worktrees
---
Worktree setup steps are detected for Cargo (`Cargo.lock`), Go (`go.sum`), Bundler (`Gemfile.lock`) and Gradle (`gradlew`). A step's new `warm` command runs only when the template is built, filling the build caches that every copy inherits: Rust worktrees start with the template's `target/`. The first template build, which a `gm worktree new` waits for, leaves warming to the hub's next pass.

---
type: fixed
scope: hub
---
Your own git settings no longer change what gittem sees. With `diff.noprefix`, `diff.mnemonicPrefix` or `diff.external` (difftastic) in `~/.gitconfig`, conflicts disappeared and `gm test --affected` said that no tests were affected.

# Security

## Report a vulnerability

Report it privately: open [a security advisory](https://github.com/picolayer/gittem/security/advisories/new) ("Report a vulnerability" on the repository's Security tab). Please don't open a public issue for it.

Say which version you used (`gm --version`), what an attacker needs, and the steps that show it. Leave out real secrets and private code.

## Which versions get fixes

The latest release and `main`. gittem is a proof of concept: older releases aren't patched, so update to the fixed one.

## What counts

- **The hub:** reaching its API without the token, getting the token, or one paired teammate doing more than pairing allows.
- **Secrets:** an agent or another program getting a value the reviewed `.gittem/secrets.yaml` doesn't give it, or a value left in a log, a file or an answer. What `gm run` can't hide from a command that receives a secret is described under [limits](docs/guide/secrets.md), and isn't a vulnerability.
- **Hooks and MCP tools:** reading, writing or running something outside the project they were asked about, or a repository's files making them do so.
- **The installer and release archives:** anything that lets someone else's code be installed as gittem.

The hub trusts programs that run as your own user. A program that can already read your home folder can read the hub's token: that isn't a vulnerability by itself.

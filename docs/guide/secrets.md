# Secrets

Secrets (API keys, database passwords) come from your team's secret manager. Today that is AWS Secrets Manager. They are kept encrypted on your machine and given to the commands that need them. No `.env` file holds them. Agents can use them without seeing them, within the limits the reviewed policy sets.

| | |
|---|---|
| GUI | **Settings → Secrets**: what's on this machine, what agents may use, and who used what |
| CLI | [`gm secrets`](../reference/cli.md#gm-secrets), [`gm run`](../reference/cli.md#gm-run) |
| MCP | [`secrets`](../reference/mcp.md#secrets) |
| API | [`/api/secrets`](../reference/api.md#secrets-apisecrets) |

## Day to day

```sh
gm up                          # syncs the default stage's secrets along with everything else
gm run -- make dev             # the command gets them as environment variables
gm run --stage test -- uv run pytest
cd dashboard && gm run -- pnpm dev   # inside an app's folder: that app's own set
gm secrets sync                # refresh after someone rotates a secret
gm secrets list                # names per stage, never values
gm secrets log                 # who used which secrets, when
```

For an agent, it is the same `gm run`. The `secrets` MCP tool tells it which names it may use, and the `AGENTS.md` that `gm init` and `gm onboard` write tells it to use `gm run` and not to create `.env` files.

The store belongs to the repository, not the folder: every checkout and worktree of it uses one sync. A checkout without the policy file still shows the synced names on the Secrets page.

A sync that can't read a secret (the network drops, your sign-in expires) keeps the value it had. It says which ones and from when, and exits with 1, so a script notices.

The page shows what agents get under the policy they work under: the reviewed one, or a copy you trusted. When `[secrets]` in the checkout's own `gittem.toml` says something else, the page names the sections that differ.

## Programs that only read a file

Next.js, Vite, Docker Compose, .NET and Python all take variables from the environment, so `gm run -- pnpm dev` is enough for most programs. For one that reads only an env file, have `gm run` make the file:

```sh
gm run --env-file .env.local -- ./start-kiosk                         # at a path the program expects
gm run --env-file -- sh -c './start-kiosk --config "$GITTEM_ENV_FILE"'   # or tell the program where it is
```

`docker run` needs no file. Name the variables, and it takes their values from the environment:

```sh
gm run -- docker run -e MAIL_PASSWORD -e SEARCH_URL shop
```

Don't give it the file with `docker run --env-file`. Unlike Docker Compose, it doesn't take the quotes off, so most passwords and many URLs arrive with quotes around them.

- **Where it is.** In `~/.gittem/secrets/run/`, readable only by you (`0600`). `.env.local` in the example is a link to it. gm refuses a path where a file already is.
- **How long it lasts.** Until the command ends. If gm is stopped by a signal or killed, a small process it left waiting removes the file and the link. After a power cut, the next `gm run --env-file` does.
- **What an agent's file holds.** What its environment holds, no more: placeholders for protected secrets, and nothing that is denied or waiting for approval. Output is redacted as usual, but only the command's: another program that opens the file while the command runs sees the values in it.
- **In a service or job,** use it inside the command: `run: gm run --env-file .env.local -- ./start-kiosk`.

Env files have no one format. gm quotes values so that dotenv for Node and Python and Docker Compose (`docker compose --env-file`) read them the same, and names the variables it can't do that for (a `'` or several lines, mixed with `"`, `$` or `\`).

Keep the link's name in `.gitignore`, as you would for a real `.env.local`.

## Jobs and local services

- **Jobs.** Pick a stage under **Jobs** (or pass `stage` to `POST /api/jobs` or the `run_job` MCP tool), and the node runs the command through `gm run --stage`.
- **Local services.** Give a service a `stage` in [`gittem.toml`](local-services.md) and the hub runs it with those secrets.

The logs of jobs, services and [worktree setup steps](worktrees.md) are kept, and agents can read them. So `gm run` always redacts in them, for people too, also when the command itself starts another `gm run`.

Either way, the rules follow whoever asked:

- **The hub records who asked.** The MCP server and agent-run `gm` commands say which agent they are; the GUI is a person. A job or service an agent asked for, including the wake job of a watch an agent set up, runs under agent rules.
- **The node marks an agent's job.** Every `gm run` inside it, at any depth, is treated as that agent's. That holds even if the command clears its own environment.
- **Old nodes are refused.** A node running an older gm can't apply these rules, so the hub won't give it an agent's job or a job with secrets. Restart the node with the current gm.
- **The whole job stops together.** Cancelling a job stops everything it started. A job also takes anything it left running in the background with it when it ends.

## Setting it up: `[secrets]` in `gittem.toml`

The policy is committed with the code and holds no values. It says where secrets come from, how their names map to variables, and what agents may use.

```toml
# gittem.toml
[secrets]
stages = ["development", "test", "production"]
default_stage = "development"

[secrets.source]
kind = "aws-secrets-manager"
region = "us-east-1"
profile = "myteam" # AWS_PROFILE wins when set

[secrets.naming]
stage_prefix = true # DEVELOPMENT_API_KEY is API_KEY in development
shared = true # names without a stage prefix go to every stage

[secrets.skip_tags]
PullScope = "ci-only" # synced in CI (CI=true) only, never to laptops

# one person's secrets: only the caller's own are fetched
[[secrets.personal]]
match = "^{STAGE}_DB_(?P<cluster>ADMIN|METRICS)_(?P<field>USERNAME|PASSWORD)_(?P<user>[a-z0-9_-]+)$"
as = "DB_{cluster}_EMPLOYEE_{field}"

# another stage's secret under a name of its own
[secrets.cross_stage]
production = [{ from = "development", name = "METRICS_HOST", as = "METRICS_DEV_HOST" }]

# plain values that win over synced ones (placeholders, local URLs)
[secrets.values]
test = { PAYMENTS_TOKEN = "test-placeholder" }

# folders with a set of their own
[[secrets.apps]]
path = "dashboard"
strip_prefix = "DASHBOARD_" # DASHBOARD_X moves to the dashboard as X
take = ["NEXT_PUBLIC_API_URL", "RESEND_WEBHOOK_SECRET"] # optional: only these
share = ["RESEND_API_KEY"] # also given to the dashboard, kept in the root set

[secrets.apps.values]
development = { APP_URL = "http://localhost:3000" }

[secrets.agents]
stages = ["development", "test"] # default: only default_stage
deny = ["STRIPE_*", "*_ADMIN_*"] # never given to agents
# used without being given: see "Protected secrets"
proxy = [{ name = "PAYMENTS_API_KEY", hosts = ["api.payments.example"] }]
databases = [{ url = "DATABASE_URL" }] # gm logs in to these, so the password isn't given
approve = [{ name = "PROD_DATABASE_URL", every = "run" }] # left out until a person says yes
commands = [] # if set: the only commands agents may run with secrets (globs)
```

Two secrets can end up with one name in a stage: `API_KEY` for every stage and `DEVELOPMENT_API_KEY` for development. The stage's own is used, and `gm secrets sync` names the one it leaves out.

`values` are in a committed file that anyone with the code can read, so they aren't secrets. Agents get them as they are, unless `deny` matches: `approve`, `proxy` and `databases` don't apply to them. If a name matches both, `gm secrets sync` says so. Take it out of `values` if you meant it to be a secret.

gm refuses a policy with a key it doesn't know under `agents`, or a pattern that isn't one, rather than run without that rule.

A section gm doesn't know, such as `agent` for `agents`, could be a rule for agents with a typo. Agents get no secrets until it is fixed. For people the policy keeps working without it, and `gm run`, `gm secrets` and `gm up` warn and name the nearest key gm knows.

`personal` reads who you are from AWS. With IAM Identity Center, the caller's `UserId` ends in their email, which is lowercased with `@ . -` turned into `_`. A secret that matches a `personal` rule but belongs to someone else is never read.

## Protected secrets: use an API key without having it

By default a command an agent runs gets the real value, and code the agent writes could print it or send it away. List a secret under `secrets.agents.proxy` and the command gets a placeholder instead. gm puts the value into the request on its way to the API, and only for the hosts you list:

```toml
# gittem.toml
[secrets.agents]
# url: the API takes its key in the URL
proxy = [
  { name = "PAYMENTS_API_KEY", hosts = ["api.payments.example"] },
  { name = "MAPS_*", hosts = ["*.maps.example"], url = true },
]
```

The command runs as before. Nothing in it has to change:

```sh
gm run -- sh -c 'echo $PAYMENTS_API_KEY'     # gmsecret3f0c… : a placeholder, new for every run
gm run -- sh -c 'curl -H "Authorization: Bearer $PAYMENTS_API_KEY" https://api.payments.example/v1/charges'   # works
```

How it works: for the length of the command, gm runs an HTTPS proxy on this machine and points the command at it through `HTTPS_PROXY`. For the listed hosts it uses a certificate made for this run, which only this command is told to trust. Your system's certificate settings don't change. Other hosts pass through unopened.

- **Where the value goes.** Into the `Authorization` header (Basic too), or another header whose whole value is the placeholder, such as `x-api-key`. With `url: true`, also into the path and query. Never into `User-Agent`, `Cookie`, or the request's body, which a server might store and show later.
- **What comes back.** If the API repeats the value in its answer, the command sees `[secret:NAME]`. gm can't recognize it in an answer the server compressed although gm asked for a plain one, or in one with only a part of the value.
- **Copies.** The same value under another name, or inside another variable such as a URL or JSON, becomes the placeholder too, also where it is percent-encoded or escaped there. A copy in another form, such as base64, isn't found: list that variable as well, or deny it.
- **The log.** `gm secrets log` shows each secret and host the first time a run uses them together.
- **People** get the real value, as before. To see what an agent's command gets, run it with `GITTEM_AGENT=test` set.

`agents.deny` wins over `secrets.agents.proxy`. gm refuses to run the command if a listed host isn't a host name, such as `*` or an IP address. List a host only if an agent may do there whatever the key allows: gm hides the key, and doesn't limit what it is used for.

Update gm on every machine before you rely on this: a version without it ignores `secrets.agents.proxy`, `secrets.agents.databases` and `secrets.agents.approve`, and gives the command the value.

It works with programs that read their proxy and certificates from the environment. curl, Python, Node 24 or later, git, pip and `gh` do. It doesn't work for:

- programs with a trust store of their own, such as Java;
- containers, which can't reach a proxy on this machine's loopback address;
- anything left running after `gm run` ends;
- WebSockets, gRPC, plain HTTP, and requests signed with the key (AWS) instead of carrying it.

Those requests fail or arrive with the placeholder. They never carry the value.

### Databases without the password

For Postgres, name the variables that say how to reach the database under `secrets.agents.databases`: either the one with its URL, or its parts.

```toml
# gittem.toml
[[secrets.agents.databases]]
url = "DATABASE_URL"

[[secrets.agents.databases]]
password = "REPORTS_DB_PASSWORD"
host = "REPORTS_DB_HOST"
port = "REPORTS_DB_PORT"
user = "REPORTS_DB_USER"
```

An agent's command then gets a `DATABASE_URL` that points at a port gm listens on, with a placeholder for the password. gm checks the placeholder, logs in to the real server and passes everything through from there. `psql`, migrations and your app work as before:

```sh
gm run -- sh -c 'psql "$DATABASE_URL" -c "select count(*) from orders"'
```

- **The connection to the server** follows the URL's `sslmode`. With `verify-ca` or `verify-full`, gm checks the certificate and the host name, against `sslrootcert` if the URL has it. gm never sends the password itself over a connection that isn't encrypted and checked. That includes a server on this machine, because any program can listen on its port while it is down. Most servers ask for a proof instead (`scram-sha-256`, `md5`). For one with `password` logins and no certificate the system trusts, change it to `scram-sha-256`.
- **The user** is always the one in the URL, whichever one the command asks for.
- **What it doesn't do:** limit what the user may do in the database. Someone logged in can often change their own password, for example. Give agents a database user with only the rights they need.
- **The program has to read the port variable.** gm sets it even if you have none stored, because the port on this machine isn't 5432.
- **Not covered:** other databases, several hosts in one URL, Unix sockets, client certificates, and containers, which can't reach this machine's loopback address. gm leaves such a variable out and says why, rather than give it as it is.

## Ask a person first

A secret under `secrets.agents.approve` stays out of an agent's commands until a person says yes:

```toml
# gittem.toml
[secrets.agents]
# one yes lasts for the agent's session
# asked for every command
approve = [{ name = "PAYMENTS_*" }, { name = "PROD_DATABASE_URL", every = "run" }]
```

The agent's commands run without these, and gm says which were left out. When a command needs one, the agent asks by name:

```sh
gm run --ask PAYMENTS_API_KEY -- uv run pytest tests/payments
```

The request appears at the top of every page of the GUI, with the agent, the secret, the command and the folder. Choose **Allow** or **Refuse** there, or answer in a terminal:

```sh
gm secrets approve               # what is waiting, and what is approved
gm secrets approve 3f0c9a12      # yes
gm secrets approve 3f0c9a12 --refuse
```

- **The command waits** up to 100 seconds. After that the request stays open for 15 minutes, and running the same command again picks up the answer.
- **A yes for a session** ends when the agent's process does, after 12 hours, or when you choose **Revoke** on the Secrets page. A command that was detached from the agent (`nohup … &`) has no session, so a yes for it covers that command only.
- **After a no,** gm refuses the same question for 10 minutes, so an agent can't keep asking.
- **Copies** of the value, under another name or inside another variable such as a URL, are left out too.
- **What you see** is all of the command. Characters that can't be seen or that turn the direction of text around are written out, like `\u{202e}`, so read a request that has one twice.
- **A yes is for the command, not for what it runs.** `make report` can do anything the Makefile says at that moment, and the agent can change the Makefile.
- **Requests and answers** are in `gm secrets log`.

This works together with [protected secrets](#protected-secrets-use-an-api-key-without-having-it): approve the use, and the command still gets only a placeholder. Jobs and services an agent starts can't ask, so they run without these secrets.

## What agents can and can't do

| | People | Agents |
|---|---|---|
| `gm run` | any stage | only `agents.stages`, minus `agents.deny`; only `agents.commands` if set |
| Secrets under `secrets.agents.proxy` | the value | a placeholder; gm sends the value only to the listed hosts |
| Databases under `secrets.agents.databases` | the password | a placeholder; gm logs in for them |
| Secrets under `secrets.agents.approve` | the value | left out until a person approves |
| Output | as is in a terminal (`--redact` to mask); redacted in jobs, services and worktree setup | each value shown as `[secret:NAME]` |
| Policy used | the working copy | the copy **merged on the default branch**, or one a person approved with `gm secrets trust` |
| `gm secrets get / set / unset / export / trust` | yes | refused |
| Every use | logged | logged, including refusals |

An agent that edits `gittem.toml` to give itself more gets nothing until the change is merged on `origin`. A local commit to `main` doesn't count, and neither does a branch it pushed and calls the default one: `default` under `[branches]` in `gittem.toml` counts as merged, too.

The store is shared by every checkout, so what is in it can come from a sync under another policy, such as the one in a worktree. A sync an agent starts always uses the reviewed policy, and agents get a stored secret only under the name the reviewed policy gives it. gm names what it leaves out for that reason: sync again once the policy is merged.

gm recognizes an agent by `GITTEM_AGENT`, by the agent's own environment markers (`CLAUDECODE`, `CODEX_SANDBOX` and others), by an agent among its parent processes (`claude`, `codex`, `cursor-agent`, `aider`, `gemini`, `opencode`, `goose`, `amp`), or by a parent process that a gittem node or hub started for an agent.

## Limits: what is guaranteed and what is best-effort

- **Guaranteed:**
  - No plaintext secret files, except the one `gm run --env-file` makes for as long as its command runs, and what a person writes with `gm secrets export`.
  - Values are encrypted at rest with XChaCha20-Poly1305. Each stage's file is bound to its stage.
  - The key is in the macOS keychain. gm reads it without a prompt, and any other program needs your approval.
  - On Linux the key is in the Secret Service (GNOME Keyring, KWallet, KeePassXC) when one is running the first time gm needs it, and otherwise in a file only you can read, `~/.gittem/secrets/store.key`. Any program of yours can read that file and open the store with it. A key file from before moves in. The service keeps the key off the disk in the clear; it doesn't ask before another program of yours reads it. If the service can't be reached later, for example over SSH, gm says so and makes no new key.
- **Best-effort:**
  - **Everything local.** Anything that runs as you can rewrite local files and git refs: the store, the trust record, `origin/main`. Against an agent that sets out to get around them, these checks slow it down rather than stop it. They reliably stop the usual ways secrets leak: `.env` files, values in output and logs, and agents casually reaching for production.
  - **Recognizing agents.** An agent that runs gm from a detached process with its markers removed looks like a person, and gets every value of the stage unredacted, protected and denied ones too. This is not a security boundary between programs that run as the same user.
  - **Approvals.** A request and its answer are files beside the store, and the hub takes an answer from anything that has its token. They stop an agent from using a secret unasked. A yes for a name also covers a secret of that name in the folder of an app. They don't stop one that forges the answer, by writing it into the request's file.
  - **`agents.commands`** compares the text of the command. It doesn't check which program that is, or what the scripts it runs contain, and an agent can change both. It keeps secrets out of commands that don't need them; it doesn't confine an agent.
  - **The hub token.** The hub tells agents from people by what the caller says about itself. Anything that can read `~/.gittem/hub.token` can call the hub as a person.
  - **Redaction.** Values are masked in output, however it is split into writes, and so are the forms they turn up in by accident: base64 (also inside a longer text, URL-safe, or broken into lines), hex, URL encoding and JSON. The password in a URL, the lines of a key and the passwords, tokens and keys in a JSON secret are masked on their own too. Left as they are, because they would match ordinary text: values shorter than 6 characters, numbers shorter than 8, and everyday words and addresses such as `postgres`, `password`, `eu-west-1` or `http://localhost:3000`. A program can still show a value it was given in a form of its own (reversed, one character per line) or send it elsewhere.
  - **Only gm's own output.** Redaction covers what goes through `gm run`. A file a command writes a value to, and output an agent reads some other way, are not covered.
- **Protected secrets** (`secrets.agents.proxy`, `secrets.agents.databases`): the value never enters the agent's command, so printing the environment, changing the code that uses the key, or sending the variable elsewhere gives away a placeholder. It is still in gm, which runs as the same user. An agent that attacks gm itself, or reads the store and its key file on Linux, is the case above under "everything local". For untrusted work, run the agent as another user or in a VM.
- **Everything else an agent's command gets** is a real value. The command can write it to a file, send it anywhere, or show it in a form gm doesn't recognize, and other programs of yours can read it from the command's environment. Keep production out of `agents.stages` and narrow what agents get with `deny` and `commands`.

[`bench/secrets/`](https://github.com/picolayer/gittem/tree/main/bench/secrets) tries 30 ways an agent might get at secrets against invented ones, and lists which hold and which leak.

## What `gm up` sets in your agents

In a project with secrets, `gm up` offers two changes to the settings of the agents on this machine. It shows each as a diff and asks first (`--yes` agrees, and without a terminal it only shows them). It adds to the file and leaves the rest as it is, comments included. `gm down` in your last project takes out exactly what it added.

| Agent | File | Added | What it does |
|---|---|---|---|
| Claude Code | `~/.claude/settings.json` | `Read(~/.gittem/secrets/**)` and `Edit(~/.gittem/secrets/**)` under `permissions.deny` | Its file tools, and file commands it recognizes in Bash such as `cat`, don't open the store. A program it runs still can. |
| Codex | `~/.codex/config.toml` | `ignore_default_excludes = false` under `[shell_environment_policy]` | Commands don't get variables with `KEY`, `SECRET` or `TOKEN` in their name from the shell Codex was started in. Commands under `gm run` get theirs as before. |

Codex's setting also holds back tokens you want it to have, such as `GH_TOKEN`: say no, or allow them in `config.toml` ([its settings](https://learn.chatgpt.com/docs/config-file/config-reference.md)). gm changes nothing when you have already chosen what Codex passes on, when a file can't be read, or when it is a link to your dotfiles.

These keep agents from meeting a value by accident. They don't stop one that looks for a way around them.

## Moving off `.env` files

1. Let gm propose the policy from what you have today:

   ```sh
   gm secrets import scripts/pull-env.sh            # prints the proposal, and what it couldn't work out
   gm secrets import scripts/pull-env.sh --write    # adds [secrets] to gittem.toml, if there is none
   gm secrets import .env.example web/.env.example  # only names: you add where they come from
   ```

   It reads shell, Python, JavaScript and TypeScript scripts, and JSON or YAML files that map variables to secret names. It follows calls to AWS Secrets Manager, the script's own functions around them, and loops over lists and mappings written in the script. From these it works out the stages, the region and profile, renamed secrets, one person's secrets, and which folder's `.env` gets which variable.

   gm only reads the text. It never runs the script or fetches anything, and it refuses to open a `.env` file. A value written in the script is reported by its variable and line, not repeated. What gm can't work out is listed by line, so check those yourself: names built while the script runs, secrets found by listing, tags, and secret managers other than AWS.
2. Compare: `gm secrets sync --dry-run` lists the names each stage would get, and `gm secrets list` shows each name and where it came from. gm syncs every secret that matches the naming rules, which can be more than your script wrote.
3. Replace `make env && make dev` with `gm run -- make dev`. Docker Compose, Next.js, .NET and Python all read the process environment.
4. For a program that only reads a file, use [`gm run --env-file`](#programs-that-only-read-a-file). `gm secrets export --out <file>` writes one that stays until you delete it (people only, and logged).
5. Delete the old `.env` files.

Files that tools generate from secrets (for example a .NET `appsettings.*.json` produced by a formatter script) are not built by gm yet. Keep that script, and run it through `gm run`.

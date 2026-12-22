# gittem spec — The private network underneath

Part of the [gittem spec](../VISION.md) · Draft v0.1

## 21. The private network underneath

gittem runs on machines people own: laptops that move, an always-on box at home or in the office, containers, phones. Hubs, nodes and teammates have to find each other, know who is asking, and keep working when one of them is away. This is the layer that does that. It's plumbing: it has no page or product of its own, and people meet it as machines that connect and teammates who appear.

Status: **planned**. Two parts exist and stay: each hub's key, and the team's signed log.

### 21.1 What needs it

| Part of gittem | How it connects today | What's missing |
|---|---|---|
| **Hub and nodes** ([§7.5](03-agents-and-devices.md#75-device-fabric-your-devices-and-the-cloud-as-one-c5)) | A node opens a WebSocket to the hub's address, with the hub's token | A key for each machine, so one can be revoked. Encryption without setting up TLS or a VPN. A way to the hub from outside its network |
| **Teammates' hubs** ([§7.6](03-agents-and-devices.md#76-team-fabric-and-agent-coordination-c6)) | Pinned ed25519 keys and signed requests, on a listener that serves only the team's routes | A path when neither hub can reach the other. Encryption: requests are signed, but travel over plain HTTP unless the network encrypts them. Removing someone for the whole team at once |
| **Messages between people and agents** | Hubs pull each other's logs every 3 seconds, with a nudge after a write | Delivery when the two are never online together |
| **Shared cache** ([§5.4](01-code-intelligence.md#54-smart-cache-a4)) | Pulled from teammates' hubs | Large files from the nearest machine that has them, resumed after a break |
| **Sessions that move between machines** (§7.5) | Not built | A steady, private path for a worktree and a transcript |
| **The phone** ([§7.7](03-agents-and-devices.md#77-mobile-app-c7)) | The hub's web GUI, on the same network | Reaching the hub from anywhere, without opening a port |
| **Internal apps** ([D8](../VISION.md#2-pillars)) | Not built | Serving a dashboard or tool from a teammate's machine to the people allowed to see it |

Each could solve this for itself. Then each would have its own keys, its own idea of who may do what, and its own way of being offline.

### 21.2 The layers

**1. Identity.** Every person, machine and agent has one.
- A person's key signs the keys of their machines. A lost laptop is revoked without touching the others.
- An agent is named under its person and machine, with grants of its own. It never has all of its person's rights.
- Pairing stays as it is: a one-time code, and keys that are pinned.

**2. Reach.** gittem dials a key, not an address. It tries the local network and any addresses it knows, then a direct path through both routers, then a relay.
- **Candidate: [iroh](https://github.com/n0-computer/iroh).** It's a Rust library (MIT or Apache-2.0) that dials by public key over QUIC, encrypts every connection to that key, goes direct when it can and falls back to a relay when it can't. Its addresses are ed25519 public keys, which is what a hub's identity already is, so paired teammates could be dialed by the key they've pinned.
- A relay passes on traffic it can't read, though it can see which keys talk and when. Teams can run their own.
- **Networks people already have keep working.** A LAN, a VPN or a tailnet is one more way to reach the same key. Embedding Tailscale instead was considered: its Rust library is still marked experimental, and it needs a coordination server, Tailscale's or one the team runs.

**3. Permission.** Being on the network grants nothing.
- A grant says who may do what, on which project, until when. The rule for teammates today becomes the rule everywhere: a narrow set of routes, each checked against the caller's key.
- A machine can serve several people. Its owner grants each of them their own limits (projects, kinds of job, hours), and revokes them one at a time.
- Nothing that arrives over the network raises an agent's permissions ([§9.2](05-security.md#92-platform-security-s1)).

**4. Shared state.** The log the team has now: one per author, append-only, each event signed and numbered, folded into the same result on every hub.
- New kinds of shared state use the log first: notes, session handoffs, grants, revocations.
- A library for merging documents (Automerge or Loro, both Rust and MIT) is added only when people need to edit the same text at the same time. Nothing in gittem does yet.

**5. Delivery.** To one person or agent, to a group, or to whoever is away.
- Events are signed one by one, so any member can hold another's and pass them on, and the receiver can still check who wrote them. What changes is that a hub accepts an event from any member, not only from its author.
- One machine that is always on, such as a Mac mini or the team hub, keeps what the others missed. It's a convenience, not an authority: any member can do it, and losing it loses nothing the others still have.

**6. Record.** Which person or agent read or sent what, in the event log ([S4](../VISION.md#2-pillars)).

### 21.3 What it doesn't promise

- **"No servers."** Two laptops that are never on together need a third machine to pass things on, and some pairs of networks need a relay. The promise is that no single machine is one everyone depends on, and that work goes on offline.
- **Safety from being inside.** Many machines hold parts of the team's data, so a stolen laptop matters more. That's why grants are narrow, keys are per machine and revoking one has to reach everyone.
- **A general VPN.** It carries gittem's own traffic, and what gittem serves. It doesn't route other programs.
- **More sharing than today.** Code, output and secrets stay on their machine unless a grant names them.

### 21.4 Build order

| # | Item | Done when | Stage |
|---|---|---|---|
| N1 | **A key for each machine** | `gm node` joins with a one-time code and gets its own key. The hub's token no longer leaves the hub's machine. Revoking a node on Machines ends its connection and refuses it from then on. Nodes that joined with the token have a way over. | 1 |
| N2 | **Dial by key, encrypted** | A node and a hub on different home networks connect with no port opened and no VPN. Moving a laptop from Wi-Fi to a phone's hotspot doesn't lose a running job's output. All traffic between machines is encrypted. A LAN or tailnet is still used when it's there. | 1 |
| N3 | **Teammates over the same path** | Paired hubs reach each other by the key they've pinned, with no `--team-url`. Hubs that only know today's routes keep working through a transition. | 1, 2 |
| N4 | **Mail for whoever is away** | A message, claim or lease written while a teammate is offline reaches them through a third member, though author and reader are never online together. A changed or missing event is noticed. | 2 |
| N5 | **Revoking that reaches everyone** | Removing a person or a machine is an event in the log. Every hub that syncs after it refuses the key. | 2 |
| N6 | **Grants, and machines several people use** | An owner gives a teammate one project on one machine, during set hours. Anything outside the grant is refused, and the refusal says why. | 2 |
| N7 | **Agents hand over context directly** | A session's handoff, notes and chosen files go from one person's agent to another's, under a grant, and arrive marked as another person's words. | 2 |
| N8 | **Internal apps to teammates** | A dashboard served by one machine opens for the people granted it, who are identified by their key, with nothing hosted elsewhere. | 2 |

**First, a spike.** Before N1 fixes the format of keys and codes: iroh between two machines on different networks, measured. How often the path is direct, time to connect and to reconnect after a network change, speed on a LAN against today's HTTP, memory and battery when idle, and what it adds to the size of `gm`. If it doesn't hold up, only layer 2 changes.

**First results (December 22).** iroh 1.7 between a Mac and a Linux machine on two home networks, with no port opened, port mapping off and Tailscale's addresses kept out:

| Measured | Result |
|---|---|
| Direct path | 35 of 35 new connections, each with a new key and port |
| First answer, dialed by key alone | 0.19 s median once the endpoint is online; 0.30 s when dialing at once, through the relay |
| Endpoint start until it's online | 3.1 s, every time. Not explained yet; the endpoint had IPv4 only |
| Speed, direct | 38–41 Mbit/s down and 88–108 up. TCP over Tailscale between the same machines: 35–37 and 82–98 |
| Speed, public relay | About 1 Mbit/s: enough for messages, not for caches or worktrees |
| Idle, one connection | 20 MB of memory for the whole test process, 0.02 s of CPU in 30 s |
| Process frozen, as in sleep | After 20 s it carries on. After 50 s the connection is gone and has to be dialed again |
| Size of `gm` | 54.3 MB to 62.2 MB, and 126 more crates in the lock file |

So iroh stays the candidate. N2 has to resume a job's output itself after a new dial, since a connection doesn't outlive a longer sleep. Not measured yet: a phone's hotspot or another strict network, changing networks during a connection, a LAN, and battery.

The open questions are in [§16](10-open-questions.md#16-open-questions), 26 to 28.

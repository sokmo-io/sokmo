# Developer documentation

These pages describe how Sokmo works inside and what it does on your servers. The guide for using the panel is on [sokmo.io/docs](https://sokmo.io/docs/).

## How it is built

| Page | What it covers |
|---|---|
| [Architecture](architecture.md) | The panel, the agent, the servers and a deploy |
| [Commands of the agent](agent-commands.md) | Each command of the agent: who calls it, what it changes and checks, and whether it is safe to send twice |
| [Server scripts](../ops/README.md) | Every script and template that runs on a server |
| [Checking the layout](responsive.md) | Finding layout problems on phones, tablets and zoomed pages |
| [Decisions](decisions/) | The design decisions so far, and why |
| [Roadmap](roadmap.md) | What is done, and what comes next |
| [When a page needs to react again](research/hook-dependencies.md) | Why some React effects leave out a dependency on purpose |

## Servers and sites

| Page | What it covers |
|---|---|
| [Builds on your own server](builds.md) | How a Laravel PHP app is built on its server, and what that needs |
| [Rust, Go and PHP versions](build-versions.md) | Pinning and raising the version that builds an app |
| [The panel in Docker](docker.md) | The demo, a panel of your own, its address, updates and copies |
| [Connect servers](connect-servers.md) | What a server needs, and what happens to programs that run there already |
| [The domains of a site](domains.md) | The main domain, redirects, and what to do when `www` and the bare domain change places |
| [Protection of a site](protection.md) | Turning scanners away, limits for sign-ins and requests, and who is allowed |
| [The queue of a site](queue.md) | What a queue is, what each sentence on its page means, and what to do |
| [Redis for a site](redis.md) | What it is good for, what Sokmo sets, what happens when it is full, and what is lost with it |
| [The security checks of a server](security-checks.md) | The 14 checks, who recommends them, and what is left out |
| [Versions that get fixes](supported-versions.md) | Which versions get fixes, and the list of parts in each release |

## Data

| Page | What it covers |
|---|---|
| [Backups](backups.md) | Backing up databases on a schedule, what gets deleted, the key that opens a backup, and restoring by hand |
| [Who trusts whom](trust.md) | The parts of a panel you host yourself, what each may do, and what somebody has who gets one of them |
| [What your panel sends out](connections.md) | Every connection to the outside, why it is made and how to turn it off |
| [What your panel keeps](data.md) | How long each kind of data stays, and what is left after a site or a person is removed |

## Being told, and telling others

| Page | What it covers |
|---|---|
| [Status pages](status-pages.md) | Public pages with uptime and incidents, and what they never show |
| [MCP](mcp.md) | Connecting agents and the tools they can use |
| [Notifications](notifications.md) | Channels, quiet hours, the daily summary and a warning when Sokmo itself is down |
| [Mail for the panel](mail.md) | Sending invitations and alerts by email |
| [When you cannot sign in](lost-sign-in.md) | Opening an account again after a lost password or second factor |

## Connecting a server to a local panel

Use an empty panel with your own account, not the demo data.

1. Set `APP_URL` in `.env` to a public `https://` address that the server can reach.
2. Run the scheduler in a second terminal, for health checks and backups: `cargo run -- schedule:work`. `npm run dev` does not start it.
3. Add the server in the panel. [Connect servers](connect-servers.md) lists what it needs and what happens to programs that already run on it.

Do not run the scheduler with the demo data. Its sites do not exist, so they would be shown as down.

With `SOKMO_DEMO=true` and `SOKMO_REQUIRE_TWO_FACTOR=false` the demo data opens without a sign-in, and nothing can be changed. A panel without the demo team still asks people to sign in, but reaches no server while the setting is on.

`cargo run -- db:seed demo_past` fills an empty panel with the demo data and a past: a day of server readings, uptime, updates and two weeks of backups.

`cargo run -- db:seed fleet` adds a second demo team with 20 servers and 400 sites.

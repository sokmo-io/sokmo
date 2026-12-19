# Decisions

Each decision gets one short entry: what was decided, when, and why. To change a decision, add a new entry rather than editing an old one.

| # | Date | Decision | Why |
|---|---|---|---|
| 0001 | 2026-12-19 | Build the panel with **Laravel for Rust** + Inertia React, not Laravel PHP | Owner's choice. The panel is a single binary that deploys itself the same way it deploys apps, and it uses the framework it serves. |
| 0002 | 2026-12-19 | Apps run under **systemd + Caddy**, with no Docker | Laravel Rust and Go apps are single binaries. The official deployment guides use a process manager plus cron. Running without Docker keeps servers simple, and it is the difference from Coolify. |
| 0003 | 2026-12-19 | SSH through the system `ssh` binary (Laravel Processes), not the `russh` crate | It needs less code, follows the usual OpenSSH config, and is easy to fake in tests. `russh` stays an option. |
| 0004 | 2026-12-19 | MCP through the `rmcp` crate inside the panel | Laravel for Rust has no MCP package. `rmcp` is the official Rust SDK. |
| 0005 | 2026-12-19 | **Build in CI**, never on the server | The servers need no Rust or Go toolchain, and deploys stay fast and predictable. |
| 0006 | 2026-12-19 | v0.1 covers Rust and Go only. PHP comes in v0.2 | It is for the owner's own use first. Codex suggested leading with PHP for adoption (PRD Q5). |
| 0007 | 2026-12-19 | Name **Sokmo** (Kelantanese for "always"), domain `sokmo.io` | The owner rejected Kiln, Gantry and the coined names. `.io` matches the niche (Coolify, Ploi, RunCloud). |
| 0008 | 2026-12-19 | Panel runs on its **own small droplet** | App servers keep working when the panel is down, as with Forge. |
| 0009 | 2026-12-19 | Business model: **open source (self-hosted, free) + Sokmo Cloud (hosted panel, monthly subscription)**, the same model as Coolify | The owner wants recurring income. Both use the same code. Cloud customers pay for not running the panel themselves; their apps still run on their own servers. |
| 0010 | 2026-12-19 | Every table is scoped to a **team** from v0.1, even with one user | Cloud needs several customers on one panel. Adding team scoping later means rewriting every query and policy. |
| 0011 | 2026-12-19 | License **AGPL-3.0**, with a **CLA** from the first outside contribution, and a **trademark** on "Sokmo" | AGPL makes anyone who runs a modified Sokmo as a service publish their changes. The CLA keeps the owner able to relicense (Coolify went from AGPL to Apache in 2022) and to sell commercial licences. The trademark stops forks from using the name. See `research/licenses.md`. |
| 0012 | 2026-12-19 | **Postpone the trademark registration** (changes part of 0011) | It costs too much at this stage. Review it again before Sokmo Cloud launches or once there are paying customers. Until then the name is protected only by being used first (passing off), and the README asks forks to use another name. |
| 0013 | 2026-12-19 | License **MIT**, with no CLA (replaces 0011) | The owner wants it simple, like other popular open-source tools such as T3 Code (MIT, ~105k stars, no CLA). Coolify shows that a hosted Cloud can sell on a permissive license, because the brand and the service protect the income. The trade-off is accepted: anyone may run a hosted fork without sharing changes. |
| 0014 | 2026-12-19 | The scheduler runs from **cron** (`schedule:run` every minute) | This follows the official Laravel Rust and Go 0.4.0 deployment guides, so users find nothing unfamiliar. |
| 0015 | 2026-12-19 | Use a **GitHub App** from v0.1, not a personal token | It is the right model for Sokmo Cloud: users install the app on chosen repositories, tokens are short-lived, and there is nothing to paste. Building it once avoids a migration later. |
| 0016 | 2026-12-19 | v0.2 ships **PHP sites, backups and the installer together** | The owner wants all three in the first public release. |

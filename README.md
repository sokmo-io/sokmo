<p>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="design/logo/sokmo-logo-white.svg">
    <img src="design/logo/sokmo-logo.svg" alt="Sokmo" width="211" height="48">
  </picture>
</p>

# Sokmo

Sokmo is an open-source, self-hosted server panel for Laravel apps. It deploys them to your own servers and keeps them running.

*Sokmo* means "always" in the Kelantan dialect of Malay, as in *always up*.

> Status: planning. There is no code yet. Start with [`docs/prd/sokmo-v0.1.md`](docs/prd/sokmo-v0.1.md).

## What it is

- **For Laravel apps:** Laravel for Rust and Laravel for Go first, then Laravel PHP. Sokmo knows how each one builds, migrates, runs its queue workers and scheduler, and answers its `/up` health check.
- **On your own servers:** a DigitalOcean droplet or any Ubuntu VPS. Apps run under systemd behind Caddy, with PostgreSQL on the same server. No Docker is needed.
- **For you and your agents:** a web panel, plus a built-in MCP server so coding agents can list sites, deploy, read logs and roll back.
- **One binary:** Sokmo itself is built with Laravel for Rust and Inertia React.

## Docs

| Document | What it covers |
|---|---|
| [`docs/prd/sokmo-v0.1.md`](docs/prd/sokmo-v0.1.md) | Product requirements for the first version |
| [`docs/architecture.md`](docs/architecture.md) | How the panel, the servers and a deploy fit together |
| [`docs/mcp.md`](docs/mcp.md) | The MCP tools and how they are authorized |
| [`docs/decisions/`](docs/decisions/) | Decisions made so far and why |
| [`docs/roadmap.md`](docs/roadmap.md) | v0.1, v0.2 and v0.3 |
| [`docs/research/design.md`](docs/research/design.md) | The UI direction: calm, GitHub/Linear style, no mascot |
| [`design/logo/`](design/logo/) | The logo: mark, lockups, favicons and how to use them |

## License

[MIT](LICENSE). Copyright (c) 2026 Asyraf Hussin.

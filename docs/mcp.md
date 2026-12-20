# MCP

> Draft, 2026-12-19.

Sokmo has its own MCP server, built with the `rmcp` crate (the official Rust SDK from the modelcontextprotocol organization) inside the panel binary. It is served over HTTP and authenticated with a personal access token. Every call is written to the audit log.

## Tools

| Tool | Version | Access | What it does |
|---|---|---|---|
| `list_servers` | v0.1 | read | Servers with their status |
| `list_sites` | v0.1 | read | Sites with domain, server, current release and `/up` status |
| `site_status` | v0.1 | read | Current release, last deploy, unit states, `/up` result |
| `deploy_log` | v0.1 | read | Steps and output of a deployment (latest by default) |
| `app_log` | v0.1 | read | Last N lines (max 500) of a unit's journal |
| `deploy_site` | v0.1 | deploy | Deploy a recorded release by its full SHA; returns the deployment ID |
| `rollback_site` | v0.1 | deploy | Roll back to a kept release |
| `restart_daemon` | v0.1 | deploy | Restart the web server or a worker unit |
| `list_repositories` | v0.1 | read | Search repositories on the team’s GitHub installation by owner or name |
| `list_branches` | v0.1 | read | List branches of an accessible repository by owner/name |
| `dns_status` | v0.1 | read | Compare a domain’s A and AAAA records with a team server and show the record to set |
| `create_site` | v0.1 | admin | Create a site on a ready server and queue setup. Admin only |
| `server_metrics` | v0.2 | read | CPU, memory, disk |
| `run_command` | v0.2 | deploy | Run one allowlisted app command (`migrate --force`, `cache:clear`, …) |
| `create_connect_command` | v0.1 | admin | Create a draft with PostgreSQL 18 and return `command` (curl), `wget_command` and `expires_at`. Both commands use the same one-time token. |
| `set_env` | v0.2 | admin | Change `.env` keys; values are never echoed back |
| `create_database` | v0.2 | admin | Create a PostgreSQL database and user |

## Tokens

- Each token has one scope, `read`, `deploy` or `admin`, and each level includes the ones before it.
- Tokens are stored hashed and shown once.
- They can be revoked from the panel.
- Treat the install command as a secret. It expires in one hour or on the first report. Keep it out of logs and chat transcripts.

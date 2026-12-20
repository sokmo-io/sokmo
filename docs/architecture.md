# Architecture

> Draft, 2026-12-19. This document follows the PRD ([`prd/sokmo-v0.1.md`](prd/sokmo-v0.1.md)).

## Parts

```
 you / agent ──HTTPS──▶ Sokmo panel (own droplet)
                         ├─ Laravel for Rust + Inertia React
                         ├─ PostgreSQL (panel data)
                         ├─ Workflows: provision, deploy, rollback
                         └─ MCP endpoint (rmcp)
                               │ SSH (pinned host key, per-server identity)
                               ▼
                         App server (Ubuntu 24.04)
                         ├─ Caddy :443 ─▶ 127.0.0.1:<port>
                         ├─ systemd: <site>-web, <site>-worker@1…N
                         ├─ cron: <site> schedule:run every minute
                         └─ PostgreSQL (app data)

 GitHub push ─▶ Actions builds binary + public/ ─▶ artifact
            └─▶ webhook to Sokmo ─▶ deploy workflow
```

## Server access

The server row selects a single SSH identity. Existing rows default to `root`. Provisioning ends with agent enrollment, also available as an audited owner/admin action on ready servers. Both connections use the same pinned host key. The panel stages an encrypted Ed25519 key per server, checks the helper version over the new connection, registers each site, retires its old bootstrap key and saves `ssh_user = sokmo-agent`. A failed switch keeps root selected and reports the error. Human root login remains available under the server’s existing SSH policy.

The agent runs health checks directly. It may run `/usr/bin/dash` as any member of `sokmo-sites`, which deliberately gives the panel control of all managed sites. Each site retains a private primary group. The agent can run only `/usr/sbin/sokmo-helper` (the signed `sokmo-helper` package from apt.sokmo.io) as root. Its typed operations validate site settings, derive paths and unit names, and serialize changes under `/run/sokmo-helper.lock`. A root-only registry in `/var/lib/sokmo/sites/<id>.json` binds the UID, public ID, slug, hostnames, port and service settings. PostgreSQL uses the same ownership mark on both paths. Journal queries combine the site UID with trusted unit names or the scheduler tag.

See [agent enrollment and recovery](../ops/README.md#agent-enrollment-and-recovery) for the bootstrap trust model and upgrade checks.

## Server layout

Sites set up before per-site users were introduced must be set up again.

Each site has its own Unix user, `site_<id>`, which runs its units and owns its files. Homes are mode 750, so one site cannot read another's `.env`, storage or logs, and the units see only their own home under `/home` (`ProtectHome=tmpfs`).

```
/home/site_<id>/<site>/
  releases/<sha>/        binary, public/, resources/views/ (Rust only)
  current -> releases/<sha>
  shared/.env            mode 600
  shared/storage/        linked into every release
```

The app starts from `current/`. The official guides tell you to start the binary from the directory that holds `public/` and `storage/`, or to set `APP_BASE_PATH`.

## Deploy steps

These follow `docs/deployment.md` in laravel-rust 0.4.0 and go.laravel.com 0.4.0.

1. Download the artifact into `releases/<sha>/`.
2. Link `shared/.env` and `shared/storage/` into it.
3. `./<bin> migrate --force`. Run it once, from one server.
4. Point `current` at the new release (an atomic `ln -sfn` plus a rename).
5. For Go, run `./<bin> queue:restart` once. Restart the web unit and all workers through the helper, or directly through systemctl on root servers.
6. `./<bin> schedule:interrupt`. This matters only when the app has sub-minute tasks, and is harmless otherwise.
7. Poll `https://<domain>/up` until it answers `200`, for up to 30 seconds.
8. If it fails, point `current` back at the previous release, restart the units again, and mark the deploy as rolled back.

The web server stops gracefully on `SIGTERM`. `SERVER_SHUTDOWN_TIMEOUT` defaults to 20 seconds and must stay below systemd's `TimeoutStopSec`.

## Panel internals

- **Long operations** are Workflows. Provisioning a server and deploying a site are made of steps, and each step is an SSH command. A restart of the panel resumes at the step that had not finished.
- **Live output:** the Processes API reads output as it arrives. Each line is stored in the deployment log and broadcast to the page.
- **Secrets:** SSH keys and `.env` contents are encrypted with the panel's `APP_KEY`.

# Architecture

> Draft, 2026-12-19. This document follows the PRD ([`prd/sokmo-v0.1.md`](prd/sokmo-v0.1.md)).

## Parts

```
 you / agent ──HTTPS──▶ Sokmo panel (own droplet)
                         ├─ Laravel for Rust + Inertia React
                         ├─ PostgreSQL (panel data)
                         ├─ Workflows: provision, deploy, rollback
                         └─ MCP endpoint (rmcp)
                               │ ssh (system binary, via Processes)
                               ▼
                         App server (Ubuntu 24.04)
                         ├─ Caddy :443 ─▶ 127.0.0.1:<port>
                         ├─ systemd: <site>-web, <site>-worker
                         ├─ cron: <site> schedule:run every minute
                         └─ PostgreSQL (app data)

 GitHub push ─▶ Actions builds binary + public/ ─▶ artifact
            └─▶ webhook to Sokmo ─▶ deploy workflow
```

## Server layout

Each site has its own Unix user, `site_<id>`, which runs its units and owns its files. Homes are mode 750, so one site cannot read another's `.env`, storage or logs, and the units see only their own site directory under `/home` (`ProtectHome=tmpfs`).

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
5. `systemctl restart <site>-web <site>-worker`. For Go, also `./<bin> queue:restart`.
6. `./<bin> schedule:interrupt`. This matters only when the app has sub-minute tasks, and is harmless otherwise.
7. Poll `https://<domain>/up` until it answers `200`, for up to 30 seconds.
8. If it fails, point `current` back at the previous release, restart the units again, and mark the deploy as rolled back.

The web server stops gracefully on `SIGTERM`. `SERVER_SHUTDOWN_TIMEOUT` defaults to 20 seconds and must stay below systemd's `TimeoutStopSec`.

## Panel internals

- **Long operations** are Workflows. Provisioning a server and deploying a site are made of steps, and each step is an SSH command. A restart of the panel resumes at the step that had not finished.
- **Live output:** the Processes API reads output as it arrives. Each line is stored in the deployment log and broadcast to the page.
- **Secrets:** SSH keys and `.env` contents are encrypted with the panel's `APP_KEY`.

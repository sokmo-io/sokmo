use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::Serialize;

use crate::models::{AccessToken, AccessTokenPolicy, Team, TokenScope, User};

#[derive(Serialize)]
struct TokenRow {
    id: u64,
    name: String,
    scope: TokenScope,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_used_at: Option<Timestamp>,
    created_at: Timestamp,
}

#[derive(Serialize)]
struct Tool {
    name: &'static str,
    scope: TokenScope,
    description: &'static str,
}

/// The v0.1 MCP tools, as `docs/mcp.md` lists them...
const TOOLS: [Tool; 8] = [
    Tool {
        name: "list_servers",
        scope: TokenScope::Read,
        description: "Servers with their status",
    },
    Tool {
        name: "list_sites",
        scope: TokenScope::Read,
        description: "Sites with domain, server, current release and /up status",
    },
    Tool {
        name: "site_status",
        scope: TokenScope::Read,
        description: "Current release, last deploy, unit states, /up result",
    },
    Tool {
        name: "deploy_log",
        scope: TokenScope::Read,
        description: "Steps and output of a deployment (latest by default)",
    },
    Tool {
        name: "app_log",
        scope: TokenScope::Read,
        description: "Last N lines (max 500) of a unit's journal",
    },
    Tool {
        name: "deploy_site",
        scope: TokenScope::Deploy,
        description: "Start a deploy of a given or latest artifact",
    },
    Tool {
        name: "rollback_site",
        scope: TokenScope::Deploy,
        description: "Roll back to a kept release",
    },
    Tool {
        name: "restart_daemon",
        scope: TokenScope::Deploy,
        description: "Restart the web server or a worker unit",
    },
];

pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    let team = Team::current(&user).await?;

    let tokens: Vec<TokenRow> = AccessToken::query()
        .filter(AccessToken::team_id.eq(team.id))
        .order_by(AccessToken::created_at.desc())
        .order_by(AccessToken::id.desc())
        .get()
        .await?
        .into_iter()
        .map(|token| TokenRow {
            id: token.id,
            name: token.name,
            scope: token.scope,
            last_used_at: token.last_used_at,
            created_at: token.created_at,
        })
        .collect();
    let can_manage = user.can(AccessTokenPolicy::create, ()).await?;
    let mcp_url = format!("{}/mcp", laravel::config().app.url.trim_end_matches('/'));

    head::merge(Head::new().title("Agents"));

    Ok(inertia::render(
        "Agents/Index",
        props! { tokens, mcp_url, tools => TOOLS, can_manage },
    ))
}

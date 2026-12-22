use laravel::str::Uuid;
use std::collections::HashSet;

use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::Serialize;

use crate::http::daily::{self, CallDay};
use crate::models::{AccessToken, AccessTokenPolicy, OAuthGrant, OAuthToken, Site, Team, TokenScope, User};

#[derive(Serialize)]
struct TokenRow {
    id: Uuid,
    name: String,
    scope: TokenScope,
    /// The domains the token is limited to; `null` when it reaches every site.
    sites: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_used_at: Option<Timestamp>,
    expires_at: Option<Timestamp>,
    created_at: Timestamp,
    /// MCP calls per day over the last 14 days, oldest first.
    calls_per_day: Vec<CallDay>,
}

#[derive(Serialize)]
struct Tool {
    name: &'static str,
    scope: TokenScope,
    description: &'static str,
}

/// The MCP tools, as `docs/mcp.md` lists them...
const TOOLS: [Tool; sokmo_mcp::ToolName::ALL.len()] = [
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
        description: "Deploy a recorded release by its full SHA",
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
    Tool {
        name: "create_connect_command",
        scope: TokenScope::Admin,
        description: "Get a one-time command to connect a new server",
    },
    Tool {
        name: "list_repositories",
        scope: TokenScope::Read,
        description: "Search repositories on the team’s GitHub installation by owner or name",
    },
    Tool {
        name: "list_branches",
        scope: TokenScope::Read,
        description: "List branches of an accessible repository by owner/name",
    },
    Tool {
        name: "dns_status",
        scope: TokenScope::Read,
        description: "Compare a domain’s A and AAAA records with a team server and show the record to set",
    },
    Tool {
        name: "create_site",
        scope: TokenScope::Admin,
        description: "Create a site on a ready server and queue setup. Admin only",
    },
    Tool {
        name: "list_env",
        scope: TokenScope::Read,
        description: "List environment key names and types",
    },
    Tool {
        name: "get_env",
        scope: TokenScope::Admin,
        description: "Reveal a Config value and record it in the Diary",
    },
    Tool {
        name: "set_env",
        scope: TokenScope::Admin,
        description: "Set an environment key without returning its value",
    },
    Tool {
        name: "queue_status",
        scope: TokenScope::Read,
        description: "Database queue counts and the latest 50 failed jobs",
    },
    Tool {
        name: "retry_failed_job",
        scope: TokenScope::Deploy,
        description: "Retry one failed job by ID",
    },
    Tool {
        name: "server_metrics",
        scope: TokenScope::Read,
        description: "Stored CPU, memory, disk, load and uptime over 1 or 24 hours",
    },
    Tool {
        name: "run_command",
        scope: TokenScope::Deploy,
        description: "Run migrate:status (Rust) or queue:restart (Rust and Go) in the current release",
    },
    Tool {
        name: "create_database",
        scope: TokenScope::Admin,
        description: "Queue setup to create a site's missing managed PostgreSQL database",
    },
    Tool {
        name: "list_members",
        scope: TokenScope::Read,
        description: "People in the team with role and last active, without emails",
    },
];

pub async fn index(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Page> {
    let team = Team::current(&user).await?;

    let calls = daily::calls_per_day(team.id, &daily::local_now(&request)).await?;
    let mut names = HashSet::new();
    let tokens: Vec<TokenRow> = AccessToken::query()
        .filter(AccessToken::team_id.eq(team.id))
        .order_by(AccessToken::created_at.desc())
        .order_by(AccessToken::id.desc())
        .with(AccessToken::sites)
        .get()
        .await?
        .into_iter()
        .map(|token| {
            // Calls logged before they carried the token's id name it instead: the newest token
            // of that name gets them.
            let newest_of_name = names.insert(token.name.clone());
            TokenRow {
                calls_per_day: calls.for_token(token.id, &token.name, newest_of_name),
                id: token.public_id,
                name: token.name,
                scope: token.scope,
                sites: token.limited_to_sites.then(|| {
                    let mut domains: Vec<_> = token.sites.iter().map(|site| site.domain.clone()).collect();
                    domains.sort();
                    domains
                }),
                last_used_at: token.last_used_at,
                expires_at: token.expires_at,
                created_at: token.created_at,
            }
        })
        .collect();
    let sites: Vec<_> = Site::query()
        .filter(Site::team_id.eq(team.id))
        .order_by(Site::domain)
        .get()
        .await?
        .into_iter()
        .map(|site| serde_json::json!({ "id": site.public_id, "domain": site.domain }))
        .collect();
    let can_manage = user.can(AccessTokenPolicy::create, ()).await?;
    let mcp_url = crate::actions::oauth::resource();
    let active = OAuthToken::query()
        .filter(
            OAuthToken::grant_id.eq(OAuthGrant::id)
                & OAuthToken::revoked_at.is_null()
                & OAuthToken::expires_at.gt(laravel::now().timestamp()),
        )
        .select_column(OAuthToken::id);
    let grants: Vec<_> = OAuthGrant::query()
        .filter(OAuthGrant::team_id.eq(team.id) & OAuthGrant::revoked_at.is_null())
        .filter(laravel::db::exists(active))
        .with((OAuthGrant::client, OAuthGrant::user))
        .order_by(OAuthGrant::id.desc())
        .get()
        .await?
        .into_iter()
        .map(|grant| {
            serde_json::json!({
                "id":grant.public_id,"name":grant.client.name,"scope":grant.scope,
                "workspace":team.name,"signed_in_by":grant.user.name,"last_used_at":grant.last_used_at
            })
        })
        .collect();

    head::merge(Head::new().title("Agents"));

    Ok(inertia::render(
        "Agents/Index",
        props! { tokens, grants, sites, mcp_url, tools => TOOLS, can_manage },
    ))
}

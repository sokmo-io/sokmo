use laravel::str::Uuid;
use std::collections::HashSet;

use laravel::db;
use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::time::{Timestamp, ZonedDateTime};
use serde::Serialize;
use sokmo_mcp::ToolName;

use crate::actions::oauth;
use crate::http::daily::{self, CallDay};
use crate::models::{AccessToken, AccessTokenPolicy, OAuthGrant, Site, Team, TokenScope, User};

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
struct SiteChoice {
    id: Uuid,
    domain: String,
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
        description: "Roll back to a kept release that worked",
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
        name: "inspect_repository",
        scope: TokenScope::Read,
        description: "Say what the app in a repository is, what it needs and what is still missing",
    },
    Tool {
        name: "dns_status",
        scope: TokenScope::Read,
        description: "Compare a domain’s A and AAAA records with a team server and show the record to set",
    },
    Tool {
        name: "create_site",
        scope: TokenScope::Admin,
        description: "Create a site from a repository and a domain, and fill in the rest. Admin only",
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
        name: "server_security",
        scope: TokenScope::Read,
        description: "What to look at for the safety of a server. Details only for owners and admins",
    },
    Tool {
        name: "server_tuning",
        scope: TokenScope::Read,
        description: "How the sites of a server reach their own PostgreSQL, and which could do it directly",
    },
    Tool {
        name: "apply_server_tuning",
        scope: TokenScope::Admin,
        description: "Let these sites reach PostgreSQL directly, one after the other, or go back",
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
    Tool {
        name: "set_visitors",
        scope: TokenScope::Admin,
        description: "Choose what visitors get who come to a server and to none of its sites",
    },
    Tool {
        name: "set_arrival",
        scope: TokenScope::Admin,
        description: "Say how visitors arrive at a site: straight, through Cloudflare or through your own proxies",
    },
    Tool {
        name: "get_protection",
        scope: TokenScope::Read,
        description: "What the web server of a site refuses, and how much it refused",
    },
    Tool {
        name: "set_protection",
        scope: TokenScope::Admin,
        description: "Turn the protection of a site off, to Watch or on, and change its limits",
    },
    Tool {
        name: "get_build",
        scope: TokenScope::Read,
        description: "Where a site is built, how its last build on the server went, and a failed build on GitHub",
    },
    Tool {
        name: "set_build",
        scope: TokenScope::Admin,
        description: "Build a site with GitHub Actions or on its own server",
    },
];

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum AppState {
    /// Allowed, but it has not collected its key yet.
    Waiting,
    /// Allowed, and it never collected its key.
    Expired,
    Connected,
}

#[derive(Serialize)]
struct AppRow {
    id: Uuid,
    name: String,
    state: AppState,
    scope: TokenScope,
    workspace: String,
    signed_in_by: String,
    /// The person looking is the one who allowed it.
    mine: bool,
    last_used_at: Option<Timestamp>,
    /// What to ask first, for the person who connected it, until its first tool call.
    examples: Vec<String>,
}

/// Questions a newly connected app can answer, each with the tool it needs. `site` is one that has
/// been deployed.
fn examples(scope: TokenScope, site: Option<&str>) -> Vec<(ToolName, String)> {
    if scope == TokenScope::Unknown {
        return Vec::new();
    }
    let mut examples = match site {
        Some(site) => vec![
            (ToolName::ListSites, "Which of my sites are down?".to_owned()),
            (
                ToolName::DeployLog,
                format!("What happened in the last deploy of {site}?"),
            ),
        ],
        None => vec![
            (ToolName::ListServers, "Which servers are connected?".to_owned()),
            (ToolName::ListMembers, "Who is in my team?".to_owned()),
        ],
    };
    match (scope, site) {
        (TokenScope::Admin, _) => examples.push((
            ToolName::CreateConnectCommand,
            "Give me the command to connect a new server.".to_owned(),
        )),
        (TokenScope::Deploy, Some(site)) => {
            examples.push((ToolName::RestartDaemon, format!("Restart the web server of {site}.")));
        }
        (TokenScope::Read, Some(_)) => {
            examples.push((ToolName::ServerMetrics, "How busy are my servers?".to_owned()));
        }
        (_, None) | (TokenScope::Unknown, _) => {}
    }
    examples
}

/// The apps `user` connected in the last week that have not called a tool. Most clients list the
/// tools as soon as they connect, so a grant's `last_used_at` does not tell.
async fn uncalled(user: &User, team: &Team) -> laravel::Result<HashSet<u64>> {
    let (user_id, team_id) = (i64::try_from(user.id)?, i64::try_from(team.id)?);
    let since = laravel::now().minus(7.days()).timestamp();
    let grants: Vec<i64> = db::query!(
        "SELECT id FROM oauth_grants
        WHERE team_id = {team_id} AND user_id = {user_id} AND revoked_at IS NULL AND created_at >= {since}
            AND NOT EXISTS (
                SELECT 1 FROM audit_logs
                WHERE audit_logs.team_id = {team_id} AND actor_type = 'agent'
                    AND audit_logs.created_at >= oauth_grants.created_at
                    AND meta->'call'->>'grant_id' = oauth_grants.id::text
            )"
    )
    .select_as()
    .await?;
    Ok(grants.into_iter().map(u64::try_from).collect::<Result<_, _>>()?)
}

/// The apps of the user's team. Everyone sees the connected ones; one that is not there yet shows
/// only to the person who allowed it.
async fn apps(user: &User, team: &Team) -> laravel::Result<Vec<AppRow>> {
    let connected = OAuthGrant::connected(team.id)
        .with((OAuthGrant::client, OAuthGrant::user))
        .order_by(OAuthGrant::id.desc())
        .get()
        .await?;
    let uncalled = uncalled(user, team).await?;
    let site = if uncalled.is_empty() {
        None
    } else {
        Site::query()
            .filter(Site::team_id.eq(team.id) & !Site::current_release_id.is_null())
            .order_by(Site::domain)
            .value(Site::domain)
            .await?
    };

    let mut rows: Vec<AppRow> = oauth::unfinished(user)
        .await?
        .into_iter()
        .map(|(grant, waiting)| AppRow {
            id: grant.public_id,
            name: grant.client.name.clone(),
            state: if waiting { AppState::Waiting } else { AppState::Expired },
            scope: grant.scope,
            workspace: team.name.clone(),
            signed_in_by: user.name.clone(),
            mine: true,
            last_used_at: None,
            examples: Vec::new(),
        })
        .collect();
    rows.extend(connected.into_iter().map(|grant| AppRow {
        id: grant.public_id,
        name: grant.client.name.clone(),
        state: AppState::Connected,
        scope: grant.scope,
        workspace: team.name.clone(),
        signed_in_by: grant.user.name.clone(),
        mine: grant.user_id == user.id,
        last_used_at: grant.last_used_at,
        examples: if uncalled.contains(&grant.id) {
            examples(grant.scope, site.as_deref())
                .into_iter()
                .map(|(_, text)| text)
                .collect()
        } else {
            Vec::new()
        },
    }));
    Ok(rows)
}

async fn tokens(team_id: u64, now: &ZonedDateTime) -> laravel::Result<Vec<TokenRow>> {
    let calls = daily::calls_per_day(team_id, now).await?;
    let mut names = HashSet::new();
    let tokens = AccessToken::query()
        .filter(AccessToken::team_id.eq(team_id))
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
    Ok(tokens)
}

async fn sites(team_id: u64) -> laravel::Result<Vec<SiteChoice>> {
    Ok(Site::query()
        .filter(Site::team_id.eq(team_id))
        .order_by(Site::domain)
        .get()
        .await?
        .into_iter()
        .map(|site| SiteChoice {
            id: site.public_id,
            domain: site.domain,
        })
        .collect())
}

pub async fn index(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Page> {
    let team = Team::current(&user).await?;
    let team_id = team.id;
    let now = daily::local_now(&request);
    let can_manage = user.can(AccessTokenPolicy::create, ()).await?;

    head::merge(Head::new().title("AI clients"));

    Ok(inertia::render(
        "Agents/Index",
        props! {
            grants => inertia::lazy(async move || apps(&user, &team).await),
            tokens => inertia::lazy(async move || tokens(team_id, &now).await),
            sites => inertia::lazy(async move || sites(team_id).await),
            mcp_url => oauth::resource(),
            tools => TOOLS,
            can_manage,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_example_never_needs_more_than_the_granted_scope() {
        for scope in [TokenScope::Read, TokenScope::Deploy, TokenScope::Admin] {
            for site in [None, Some("shop.example.com")] {
                let examples = examples(scope, site);
                assert!((2..=3).contains(&examples.len()));
                for (tool, text) in examples {
                    let needs = TOOLS.iter().find(|known| known.name == tool.as_str()).unwrap().scope;
                    assert!(needs <= scope, "{text}");
                }
            }
        }
    }
}

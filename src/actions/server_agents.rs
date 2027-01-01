//! Keep the bootstrap credential until the verified agent can confirm its retirement.
use laravel::model::update;
use sokmo_engine::agent;

use crate::models::{AgentPhase, Daemon, DaemonKind, Deployment, Server, SetupStatus, Site};
use crate::services::{
    commands::require,
    jobs,
    remote::{Connection, Remote},
    ssh_keys,
};

/// An installation can bring a newer one, so the next try installs again.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
struct TooOld(String);

/// All sites of the server, when none of them is in the middle of a deploy.
async fn sites_at_rest(server: &Server) -> laravel::Result<Vec<Site>> {
    // The switch takes away the login that a site uses until it is registered, so none may be left out.
    if server.sites().filter(!Site::known_runtime()).exists().await? {
        return Err(laravel::Error::msg(
            "A newer version of Sokmo set up a site on this server. Update this Sokmo first, then try again.",
        ));
    }
    let sites = server.sites().order_by(Site::id).get().await?;
    let ids = sites.iter().map(|site| site.id).collect::<Vec<_>>();
    if !ids.is_empty()
        && Deployment::query()
            .filter(Deployment::site_id.is_in(ids))
            .filter(Deployment::active())
            .exists()
            .await?
    {
        return Err(laravel::Error::msg("Wait for deployments to finish before switching."));
    }
    Ok(sites)
}

pub async fn enroll(remote: &dyn Remote, server: &mut Server) -> laravel::Result<()> {
    server.check_agent_phase()?;
    if server.runs_panel || server.on_agent() {
        return confirm_agent(remote, server).await;
    }
    bootstrap_key(server)?;
    let sites = sites_at_rest(server).await?;
    let mut imports = Vec::new();
    let mut applications = Vec::new();
    for site in &sites {
        if site.setup_status.is_busy() || site.environment_pending_at.is_some() || site.removing() {
            return Err(laravel::Error::msg("Wait for site changes to finish before switching."));
        }
        if site.setup_status == SetupStatus::Ok {
            imports.push(format!("{}:{}", site.id, site.public_id));
        }
        applications.push(agent::apply(
            site.shared_with.map(|id| id.to_string()),
            site.public_id.to_string(),
            &site.target()?,
            server.web_server.engine()?,
            None,
        )?);
    }

    if server.agent_phase != Some(AgentPhase::Bootstrapped) {
        let root = remote.connect(server).await?;
        if server.agent_private_key.is_none() {
            let keys = ssh_keys::generate(&format!("sokmo@{}", server.public_id))?;
            update!(server {
                agent_private_key: &keys.private_key,
                agent_phase: Some(AgentPhase::KeyStored),
            })
            .await?;
        }
        let key = ssh_keys::public_key(crate::services::remote::private_key(&candidate(server))?)?;
        let role = server.role.provisioning()?;
        let (web_server, replaces) = (server.web_server.engine()?, server.agreed_key());
        let bootstrap = agent::bootstrap(&key, &imports.join("\n"), role, web_server, replaces);
        require(&root, &bootstrap).await?;
        update!(server {
            agent_phase: Some(AgentPhase::Bootstrapped)
        })
        .await?;
    }
    let verified = match verify(remote, &candidate(server)).await {
        Ok((_, version)) if !imports.is_empty() && version < agent::IMPORT_AGENT => {
            let (major, minor, patch) = agent::IMPORT_AGENT;
            Err(TooOld(format!(
                "This server has sites, so it needs sokmo-agent {major}.{minor}.{patch} or later. Its sites did not \
                 change. Try again later."
            ))
            .into())
        }
        verified => verified,
    };
    if verified.as_ref().is_err_and(|error| error.is::<TooOld>()) {
        update!(server {
            agent_phase: Some(AgentPhase::KeyStored)
        })
        .await?;
    }
    let (connection, (major, minor, patch)) = verified?;
    for command in applications {
        require(&connection, &command).await?;
    }

    // From here on even a lost SSH reply or failed database commit leaves a usable login.
    laravel::db::transaction(async |_| {
        for site in &sites {
            update!(site.daemons().filter(Daemon::kind.eq(DaemonKind::Scheduler)) {
                unit_name: DaemonKind::Scheduler.unit_name(&site.slug)
            })
            .await?;
        }
        update!(server {
            ssh_user: agent::USER,
            agent_phase: Some(AgentPhase::Verified),
            agent_version: Some(format!("{major}.{minor}.{patch}")),
        })
        .await?;
        Ok(())
    })
    .await?;
    retire(remote, server).await
}

async fn confirm_agent(remote: &dyn Remote, server: &mut Server) -> laravel::Result<()> {
    if server.runs_panel {
        let (_, (major, minor, patch)) = verify(remote, &candidate(server)).await?;
        return update!(server {
            ssh_user: agent::USER,
            agent_version: Some(format!("{major}.{minor}.{patch}")),
        })
        .await;
    }
    let (connection, _) = verify(remote, server).await?;
    if server.agent_phase == Some(AgentPhase::Verified) {
        let status = require(&connection, &agent::retirement()).await?;
        let key = bootstrap_key(server)?;
        let blob = key
            .split_whitespace()
            .nth(1)
            .ok_or_else(|| laravel::Error::msg("Invalid bootstrap key."))?;
        match status.last_line() {
            "pending" => retire(remote, server).await?,
            line if line == format!("retired {blob}") => {}
            _ => return Err(laravel::Error::msg("Could not confirm bootstrap key retirement.")),
        }
    }
    Ok(())
}

fn candidate(server: &Server) -> Server {
    let mut candidate = server.clone();
    candidate.ssh_user = agent::USER.into();
    candidate
}

fn bootstrap_key(server: &Server) -> laravel::Result<&str> {
    server
        .ssh_public_key
        .as_deref()
        .ok_or_else(|| laravel::Error::msg("Missing bootstrap key."))
}

async fn verify(remote: &dyn Remote, server: &Server) -> laravel::Result<(Connection, (u64, u64, u64))> {
    let connection = remote.connect(server).await?;
    let output = require(&connection, &agent::version()).await?;
    let text = output.lines.join("\n");
    if agent::parse_protocol(&text).is_some_and(|protocol| protocol > agent::PROTOCOL) {
        return Err(laravel::Error::msg(jobs::newer_note(&server.name)));
    }
    if agent::parse_protocol(&text) != Some(agent::PROTOCOL) {
        return Err(laravel::Error::msg("The installed agent protocol is incompatible."));
    }
    // A new server must end up with the agent this panel needs, with its settings applied.
    let required = server.required_agent().await?;
    let version = agent::parse_version(&text);
    if let Some((major, minor, patch)) = version.filter(|version| *version < required) {
        let (least, needed, least_patch) = required;
        return Err(TooOld(format!(
            "This server needs sokmo-agent {least}.{needed}.{least_patch} or later, and it has \
             {major}.{minor}.{patch}. Try again later."
        ))
        .into());
    }
    let Some(version) = version.filter(|_| agent::is_configured(&text)) else {
        return Err(laravel::Error::msg(format!(
            "The Sokmo agent on the server is not ready: {}",
            output.last_line().trim()
        )));
    };
    Ok((connection, version))
}

async fn retire(remote: &dyn Remote, server: &Server) -> laravel::Result<()> {
    let mut root = server.clone();
    root.ssh_user = "root".into();
    let connection = remote.connect(&root).await?;
    require(&connection, &agent::retire_key(bootstrap_key(server)?)).await?;
    Ok(())
}

/// Commit with the caller's final provisioning step so a crash cannot strand a server.
pub async fn finish(server: &mut Server) -> laravel::Result<()> {
    server.check_agent_phase()?;
    update!(server {
        agent_phase: None::<AgentPhase>,
        ssh_private_key: None::<String>,
        ssh_public_key: None::<String>,
        agent_error: None::<String>,
        switching_agent: false,
        agent_switch_started_at: None::<laravel::time::Timestamp>,
        provision_started_at: None::<laravel::time::Timestamp>,
        maintenance_id: None::<laravel::str::Uuid>,
        maintenance_claimed: false,
    })
    .await?;
    let waiting = server
        .sites_for_work()
        .filter(Site::setup_status.is_in([SetupStatus::Pending, SetupStatus::Failed]) & Site::setup_held.eq(false))
        .get()
        .await?;
    for site in waiting {
        crate::jobs::SetUpSite { site_id: site.id }.dispatch().await?;
    }
    Ok(())
}

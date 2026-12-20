//! Keep the root connection until the new identity has proved it can manage every site.
use laravel::model::update;
use sokmo_engine::agent;

use crate::models::{Deployment, DeploymentStatus, Server, SetupStatus, Site};
use crate::services::{commands::require, remote::Remote, ssh_keys};

pub async fn enroll(remote: &dyn Remote, server: &mut Server) -> laravel::Result<()> {
    if server.ssh_user != "root" {
        return Err(laravel::Error::msg("This server has already switched."));
    }
    let public_key = server
        .ssh_public_key
        .clone()
        .ok_or_else(|| laravel::Error::msg("Missing bootstrap key."))?;
    let root = remote.connect(server).await?;
    // The first connection may have pinned a host key. Never perform a second TOFU for the agent.
    *server = Server::find_or_fail(server.id).await?;
    let sites = server.sites().order_by(Site::id).get().await?;
    let ids = sites.iter().map(|site| site.id).collect::<Vec<_>>();
    if !ids.is_empty()
        && Deployment::query()
            .filter(Deployment::site_id.is_in(ids))
            .filter(Deployment::status.is_in([DeploymentStatus::Queued, DeploymentStatus::Running]))
            .exists()
            .await?
    {
        return Err(laravel::Error::msg("Wait for deployments to finish before switching."));
    }
    let mut imports = Vec::new();
    let mut applications = Vec::new();
    for site in sites {
        if site.setup_status == SetupStatus::Running {
            return Err(laravel::Error::msg("Wait for site setup to finish before switching."));
        }
        if site.setup_status == SetupStatus::Ok {
            imports.push(format!("{}:{}", site.id, site.public_id));
        }
        applications.push(agent::apply(site.id, site.public_id.to_string(), &site.target()?)?);
    }
    let binary = remote.helper_binary().await?;
    let keys = ssh_keys::generate(&format!("sokmo-agent@{}", server.id))?;
    let bootstrap = agent::bootstrap(binary, &keys.public_key, &imports.join("\n"));
    require(&root, &bootstrap).await?;

    // Persist the candidate for recovery before retiring the old key. Ordinary
    // connections still select root until the final update.
    update!(server {
        agent_private_key: &keys.private_key
    })
    .await?;
    let mut candidate = server.clone();
    candidate.ssh_user = agent::USER.into();
    let connection = remote.connect(&candidate).await?;
    let version = require(&connection, &agent::version()).await?;
    let fields: Vec<_> = version.last_line().split_whitespace().collect();
    if !matches!(fields.as_slice(), ["sokmo-helper", _, "protocol", v] if v.parse::<u32>() == Ok(agent::PROTOCOL)) {
        return Err(laravel::Error::msg("The installed helper protocol is incompatible."));
    }
    for command in applications {
        require(&connection, &command).await?;
    }
    require(&root, &agent::retire_key(&public_key)).await?;
    update!(server {
        ssh_user: agent::USER,
        ssh_private_key: None::<String>,
        ssh_public_key: None::<String>,
        agent_error: None::<String>,
        switching_agent: false,
    })
    .await?;
    Ok(())
}

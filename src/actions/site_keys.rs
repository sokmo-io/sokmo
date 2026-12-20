//! Developer SSH access to a site: the keys that may log in as the site's own Unix user.

use sokmo_engine::agent;

use crate::models::{Server, Site, SiteSshKey, SshKey};
use crate::services::commands::require;
use crate::services::remote::Remote;

/// The public key lines granted to `site`, oldest grant first.
pub async fn granted_lines(site: &Site) -> laravel::Result<Vec<String>> {
    let grants = SiteSshKey::query()
        .filter(SiteSshKey::site_id.eq(site.id))
        .order_by(SiteSshKey::id)
        .get()
        .await?;
    let ids: Vec<u64> = grants.iter().map(|grant| grant.ssh_key_id).collect();
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let keys = SshKey::query().filter(SshKey::id.is_in(ids.clone())).get().await?;
    Ok(ids
        .iter()
        .filter_map(|id| keys.iter().find(|key| key.id == *id))
        .map(|key| key.public_key.clone())
        .collect())
}

/// Writes the site's granted keys to its server. Only servers run by the Sokmo agent can: the
/// keys go to a root-owned file through the helper, never to a file the site could change.
pub async fn sync(remote: &dyn Remote, site: &Site) -> laravel::Result<usize> {
    let server = Server::find_or_fail(site.server_id).await?;
    if server.ssh_user != agent::USER {
        return Err(laravel::Error::msg(
            "Switch this server to the Sokmo agent first (server page), then grant SSH access.",
        ));
    }
    let lines = granted_lines(site).await?;
    let count = lines.len();
    let command = agent::site_keys(site.id, lines)?;
    let connection = remote.connect(&server).await?;
    require(&connection, &command).await?;
    Ok(count)
}

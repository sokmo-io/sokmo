use super::{End, LOOKS, Of, settle, stop_there};
use crate::models::{BuildState, Server, Site, SiteBuild, newest_of};
use crate::services::jobs;
use crate::services::remote::{Connection, Remote};

/// Before the removal of a site: ends its build, and removes a packed release that no deploy took.
pub(crate) async fn clear_for_removal(
    remote: &dyn Remote,
    connection: &Connection,
    site: &Site,
) -> laravel::Result<()> {
    if !Site::for_work().filter(Site::id.eq(site.id)).exists().await? {
        return Err(laravel::Error::msg(
            "Sokmo cannot read this site's language. Update Sokmo before removing it.",
        ));
    }
    for look in 0.. {
        let open = SiteBuild::open().filter(SiteBuild::site_id.eq(site.id));
        let Some(build) = open.first().await? else {
            break;
        };
        if look == LOOKS || build.state == BuildState::Unknown {
            return Err(laravel::Error::msg("The build of this site did not end."));
        }
        let other;
        let target = if build.job_id.is_some() && build.open_server_id()? != site.server_id {
            let server = Server::query()
                .filter(Server::team_id.eq(site.team_id))
                .find_or_fail(build.open_server_id()?)
                .await?;
            other = remote.connect(&server).await?;
            &other
        } else {
            connection
        };
        stop_there(target, &build, "Sokmo").await?;
        let of = build.job_id.map_or(Of::Waiting, Of::Job);
        if Box::pin(settle(build.id, of, End::Stopped("Sokmo".to_owned()))).await?
            && build.server_id != Some(site.server_id)
            && let Some(job) = build.job_id
        {
            jobs::discard_build(target, &job.to_string()).await?;
        }
    }
    let last = newest_of(SiteBuild::query(), SiteBuild::site_id, site.id)
        .filter(SiteBuild::server_id.eq(site.server_id) & SiteBuild::job_id.is_not_null())
        .first()
        .await?;
    match last.and_then(|build| build.job_id) {
        Some(job) => jobs::discard_build(connection, &job.to_string()).await,
        None => Ok(()),
    }
}

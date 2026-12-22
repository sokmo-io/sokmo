use laravel::container::Inject;
use laravel::prelude::*;

use crate::actions::site_logs;
use crate::models::{DaemonKind, Site, SitePolicy, User};
use crate::services::remote::Remote;

#[laravel::query]
pub struct LogQuery {
    source: Option<String>,
    #[default = 200]
    lines: u32,
    since: Option<String>,
}

pub(super) fn kind(source: Option<&str>) -> laravel::Result<DaemonKind> {
    match source.unwrap_or("web") {
        "web" => Ok(DaemonKind::Web),
        "worker" => Ok(DaemonKind::Worker),
        "scheduler" => Ok(DaemonKind::Scheduler),
        _ => Err(laravel::abort(422)),
    }
}

pub async fn index(
    Authenticated(user): Authenticated<User>,
    site: Site,
    remote: Inject<dyn Remote>,
    Query(query): Query<LogQuery>,
) -> laravel::Result<Response> {
    user.authorize(SitePolicy::view, &site).await?;
    let kind = kind(query.source.as_deref())?;
    let since = query.since.as_deref();
    if since.is_some_and(|cursor| !sokmo_engine::agent::valid_journal_cursor(cursor)) {
        return Err(laravel::abort(422));
    }
    let log = site_logs::read(&*remote, &site, kind, query.lines, since).await?;
    Ok(Json(log).with_header("cache-control", "no-store"))
}

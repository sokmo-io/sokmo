use laravel::container::Inject;
use laravel::prelude::*;
use sokmo_engine::agent::ServerLog;

use crate::actions::log_sources::LogSource;
use crate::actions::site_logs;
use crate::http::server_logs::ServerLogs;
use crate::models::{Server, ServerPolicy, User};
use crate::services::remote::Remote;

#[laravel::query]
pub struct LogQuery {
    source: Option<String>,
    #[default = 200]
    lines: u32,
}

/// The log that was asked for, when the server has it and `user` may read it.
pub(super) async fn asked(user: &User, server: &Server, source: Option<&str>) -> laravel::Result<LogSource> {
    user.authorize(ServerPolicy::view, server).await?;
    user.authorize(ServerPolicy::provision, server).await?;
    if !server.settled() {
        return Err(laravel::abort(404));
    }
    let programs = server.programs().await?;
    source
        .and_then(ServerLog::parse)
        .filter(|log| ServerLogs::kept_by(server, &programs).contains(log))
        .map(|log| LogSource::Server(server.id, log))
        .ok_or_else(|| laravel::abort(422))
}

/// The newest lines, for a page that wants older ones than its stream began with.
pub async fn index(
    Authenticated(user): Authenticated<User>,
    server: Server,
    remote: Inject<dyn Remote>,
    Query(query): Query<LogQuery>,
) -> laravel::Result<Response> {
    let source = asked(&user, &server, query.source.as_deref()).await?;
    let source = source.load().await?.ok_or_else(|| laravel::abort(404))?;
    if !source.is_supported() {
        return Err(laravel::abort(409));
    }
    let log = site_logs::newest(&*remote, &source, query.lines).await?;
    Ok(Json(log).with_header("cache-control", "no-store"))
}

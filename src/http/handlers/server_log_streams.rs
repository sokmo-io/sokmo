use laravel::container::Inject;
use laravel::prelude::*;

use crate::http::handlers::server_logs;
use crate::http::handlers::site_log_streams::{self, StreamQuery};
use crate::models::{Server, User};
use crate::services::live_logs::LiveLogs;

pub async fn show(
    Authenticated(user): Authenticated<User>,
    server: Server,
    live: Inject<LiveLogs>,
    Query(query): Query<StreamQuery>,
    request: Request,
) -> laravel::Result<Response> {
    let source = server_logs::asked(&user, &server, query.source.as_deref()).await?;
    site_log_streams::open(&user, &live, source, query, &request)
}

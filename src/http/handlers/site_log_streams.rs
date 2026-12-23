use std::time::Duration;

use laravel::container::Inject;
use laravel::http::sse::{Event, EventStream};
use laravel::prelude::*;
use laravel::stream::stream;
use laravel::task;
use serde::Serialize;
use sokmo_engine::agent::valid_journal_cursor;
use tokio::time::Instant;

use crate::actions::log_sources::LogSource;
use crate::http::handlers::site_logs;
use crate::models::{Server, ServerPolicy, Site, SitePolicy, User};
use crate::services::live_logs::{End, LiveLogs, Status, Update};
use crate::services::trusted_devices::OpenSession;

/// Between two events, so fast output comes in larger pieces instead of one event for each line.
const PAUSE: Duration = Duration::from_millis(100);

#[laravel::query]
pub struct StreamQuery {
    pub(super) source: Option<String>,
    /// The last entry the page has. A browser that connects again by itself sends `Last-Event-ID`.
    after: Option<String>,
    /// Only the checks: an `EventSource` cannot say why a stream did not open.
    #[default]
    probe: bool,
}

#[derive(Serialize)]
struct State {
    state: Status,
    /// How many lines come right after this.
    waiting: u64,
    /// Older lines exist, also when fewer than usual come now.
    partial: bool,
}

#[derive(Serialize)]
struct Ended {
    reason: End,
}

pub async fn show(
    Authenticated(user): Authenticated<User>,
    site: Site,
    live: Inject<LiveLogs>,
    Query(query): Query<StreamQuery>,
    request: Request,
) -> laravel::Result<Response> {
    user.authorize(SitePolicy::view, &site).await?;
    let kind = site_logs::kind(query.source.as_deref())?;
    open(&user, &live, LogSource::Site(site.id, kind), query, &request)
}

/// Opens the stream of a log that `user` may read.
pub(super) fn open(
    user: &User,
    live: &LiveLogs,
    source: LogSource,
    query: StreamQuery,
    request: &Request,
) -> laravel::Result<Response> {
    let after = request.header("last-event-id").map(str::to_owned).or(query.after);
    if after.as_deref().is_some_and(|cursor| !valid_journal_cursor(cursor)) {
        return Err(laravel::abort(422));
    }
    if query.probe {
        return Ok(StatusCode::NO_CONTENT.into_response());
    }

    let reader = Reader {
        session: OpenSession::new(request, user)?,
        source,
    };
    let settings = live.settings;
    let watcher = live.watch(user.id, source, after);
    let events = stream! {
        let mut watcher = match watcher {
            Ok(watcher) => watcher,
            Err(reason) => {
                yield ended(reason);
                return;
            }
        };
        let renew = Instant::now() + settings.longest_stream;
        let mut check = Instant::now() + settings.rights;
        loop {
            let update = task::select! {
                update = watcher.next() => Some(update),
                () = tokio::time::sleep_until(check.min(renew)) => None,
            };
            if Instant::now() >= renew {
                yield ended(End::Renew);
                return;
            }
            if Instant::now() >= check {
                match reader.may_read().await {
                    Ok(None) => {}
                    Ok(Some(reason)) => {
                        yield ended(reason);
                        return;
                    }
                    Err(error) => {
                        laravel::report(error);
                        yield ended(End::Renew);
                        return;
                    }
                }
                check = Instant::now() + settings.rights;
            }
            match update {
                None => {}
                Some(Update::State { status, waiting, partial }) => {
                    yield Event::new("state", Json(State { state: status, waiting, partial }));
                }
                Some(Update::End(reason)) => {
                    yield ended(reason);
                    return;
                }
                Some(Update::Lines(batch)) => {
                    let cursor = batch.cursor.clone();
                    yield Event::new("lines", Json(batch)).id(cursor);
                    task::sleep(PAUSE).await;
                }
            }
        }
    };
    Ok(EventStream::new(events)
        .without_end_event()
        .with_header("cache-control", "no-store")
        .into_response())
}

fn ended(reason: End) -> Event {
    Event::new("end", Json(Ended { reason }))
}

/// Who opened the stream.
struct Reader {
    session: OpenSession,
    source: LogSource,
}

impl Reader {
    /// Why the stream must stop, by the same rules as when it opened.
    async fn may_read(&self) -> laravel::Result<Option<End>> {
        let Some(user) = self.session.user().await? else {
            return Ok(Some(End::Access));
        };
        let may_read = match self.source {
            LogSource::Site(id, _) => match Site::find(id).await? {
                Some(site) => user.can(SitePolicy::view, &site).await?,
                None => return Ok(Some(End::Removed)),
            },
            LogSource::Server(id, _) => match Server::find(id).await? {
                Some(server) => user.can(ServerPolicy::provision, &server).await?,
                None => return Ok(Some(End::Removed)),
            },
        };
        Ok((!may_read).then_some(End::Access))
    }
}

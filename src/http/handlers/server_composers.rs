//! The Composer of the builds on a server, on its Updates tab.

use laravel::inertia;
use laravel::prelude::*;
use serde::Serialize;
use sokmo_engine::build::newest_composer;

use crate::actions::server_composers::{self, Wanted};
use crate::models::{BuildsOn, Server, ServerPolicy, Site, User};

#[laravel::input]
#[validate(authorize(ServerPolicy::provision, route))]
pub struct NewComposer {
    /// `newest`, or the version from before.
    #[validate(required, max_length(32))]
    pub version: String,
    /// With `newest`: the version that the page showed as the newest.
    #[validate(max_length(16))]
    pub shown: Option<String>,
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    server: Server,
    Valid(input): Valid<NewComposer>,
) -> laravel::Result<Redirect> {
    let wanted = match input.version.as_str() {
        "newest" => Wanted::Newest(input.shown.as_deref()),
        version => Wanted::Before(version),
    };
    Box::pin(server_composers::change(&user, &server, wanted)).await?;
    inertia::flash("success", "Composer is being changed. Builds wait until it is done.")?;
    Ok(redirect!(super::servers::show, server.public_id, "updates"))
}

#[derive(Serialize)]
pub struct ComposerOfServer {
    version: String,
    /// Somebody chose it. Otherwise builds keep it up to date.
    chosen: bool,
    /// While a change to it waits, the one that the person confirmed.
    before: Option<String>,
    /// Never older than `version`. While a change to it waits, the one that the person confirmed.
    newest: Option<String>,
    /// Who builds with it.
    sites: Vec<String>,
    changing: Option<String>,
    error: Option<String>,
}

impl ComposerOfServer {
    /// `None` before the first build on this server.
    pub async fn load(server_id: u64) -> laravel::Result<Option<Self>> {
        let Some(here) = server_composers::of(server_id).await? else {
            return Ok(None);
        };
        let sites = Site::query()
            .filter(Site::server_id.eq(server_id) & Site::builds_on.eq(BuildsOn::Server))
            .filter(Site::removing_at.is_null())
            .order_by(Site::name)
            .pluck(Site::name)
            .await?;
        // A server can have a newer one than the panel has heard of.
        let newest_of = |newest: &str, before| {
            let here = [Some(&*here.version), before].into_iter().flatten();
            newest_composer(here.chain([newest])).map(str::to_owned)
        };
        let newest = match here.confirmed("newest") {
            Some(confirmed) => newest_of(confirmed, None),
            None => server_composers::newest()
                .await
                .and_then(|newest| newest_of(&newest, here.before.as_deref())),
        };
        Ok(Some(Self {
            before: here.confirmed("before").map(str::to_owned).or(here.before),
            version: here.version,
            chosen: here.chosen,
            newest,
            sites,
            changing: here.changing,
            error: here.error,
        }))
    }
}
